use std::collections::{BTreeSet, HashMap, HashSet};
use std::{
    cell::{Cell, RefCell},
    sync::Arc,
};

use glow::HasContext;

use cgmath::{vec3, Matrix, Matrix4, SquareMatrix};
use serde::{Deserialize, Serialize};

use crate::{
    asset::{
        self,
        pipelines::{
            HeightmapData, HeightmapPipeline, ModelPipeline, RawImagePipeline, TexturePipeline,
        },
        AssetCache, AssetHandle, AssetPollState, BuiltAssetPipeline,
    },
    composite::{COMPOSITE_FRAGMENT_SHADER_SOURCE, COMPOSITE_VERTEX_SHADER_SOURCE, MAX_COMPOSITE},
    geometry::{self, Geometry},
    material::{
        BasicMaterial, DepthMaterial, LitMaterial, Material, NormalDebugMaterial, SkinnedDepthMaterial,
        ReflectionMaterial, SkinnedMaterial, SkinnedNormalDebugMaterial, SkinnedTangentDebugMaterial,
        TangentDebugMaterial,
    },
    math::Angle,
    model::{GroupLayer, Model},
    render_target::{
        warn_line, PassStamp, RenderTargetBuffers, RenderTargetDescriptor, RetainedPass,
        RETAINED_MAX_WAIT,
    },
    multiview::{about_each_eye, OtherEye},
    shader::{Shader, ShaderType},
    shader_program::{ShaderProgram, UniformLocation},
    skybox::{
        SkyboxDescription, SKYBOX_FRAGMENT_SHADER_SOURCE, SKYBOX_VERTEX_SHADER_SOURCE,
        SKY_GRADIENT_FRAGMENT_SHADER_SOURCE, SKY_GRADIENT_VERTEX_SHADER_SOURCE,
    },
    terrain_renderer::TerrainRenderer,
    texture::{RuntimeTexture, Texture2D, TextureData},
    DebugRenderMode, Frame, PerView, RenderContext, RenderPass,
};

pub(crate) mod cull;
mod instanced_renderer;
mod instancing;
mod instance_cache;
pub(crate) mod residency;
mod instance_raycast;
mod material_description;
mod merge;
mod model_description;
mod terrain_materials;
mod texture_description;
pub mod text_layout;
mod text_renderer;
pub use text_renderer::{build_vertices as build_text_vertices, TextDraw};

pub use cull::{Aabb, MeshBounds};
pub use instance_raycast::{raycast_instances, BoxHit};
pub use instancing::{InstanceData, InstanceList, PaintData, PaintList};
pub use material_description::*;
pub use merge::{merge, rig, RigJoint};

use instanced_renderer::InstancedRenderer;
use residency::Used;
pub(crate) use instancing::expand_instanced;
pub use model_description::*;
pub use texture_description::*;

pub struct SceneContext {
    model_pipeline: Arc<BuiltAssetPipeline<Model>>,
    texture_pipeline: Arc<BuiltAssetPipeline<Texture2D>>,
    /// Normal maps (and future non-color maps) decode through their own
    /// pipeline so they upload as LINEAR `RGBA8` — their texels are vectors,
    /// and an sRGB decode would bend every normal (see `crate::color_space`).
    linear_texture_pipeline: Arc<BuiltAssetPipeline<Texture2D>>,
    /// Terrain detail maps decode through their own pipeline so their reduced
    /// anisotropy and mean-color scan stay scoped to them.
    terrain_detail_pipeline: Arc<BuiltAssetPipeline<Texture2D>>,
    /// Terrain colormaps: mipped, clamped, color (see `TerrainColormapPipeline`).
    terrain_colormap_pipeline: Arc<BuiltAssetPipeline<Texture2D>>,
    /// Terrain normal maps: linear, unmipped (see `TerrainNormalMapPipeline`).
    terrain_normal_map_pipeline: Arc<BuiltAssetPipeline<Texture2D>>,
    /// Terrain splat maps: linear weights, unmipped (see `TerrainSplatPipeline`).
    terrain_splat_pipeline: Arc<BuiltAssetPipeline<Texture2D>>,
    /// `Terrain.materials` layer arrays, keyed by their albedo locators joined
    /// with '\n'. Resident once built (no upload when materials toggle), like
    /// skyboxes; the maps decode through `raw_image_pipeline`.
    terrain_materials: RefCell<HashMap<String, terrain_materials::MaterialsEntry>>,
    cube: RefCell<Box<dyn Geometry>>,
    cylinder: RefCell<Box<dyn Geometry>>,
    sphere: RefCell<Box<dyn Geometry>>,
    quad: RefCell<Box<dyn Geometry>>,
    plane: RefCell<Box<dyn Geometry>>,
    // Lazily created: scenes without `Scene.instanced` allocate no instancing
    // GPU resources and take no instancing branch.
    instanced: RefCell<Option<InstancedRenderer>>,
    /// `Scene.text` leaves the walk queued this pass, drawn as one batch
    /// after the transparent pass (`draw_texts`); the renderer is lazy.
    texts: RefCell<Vec<TextDraw>>,
    text_renderer: RefCell<Option<text_renderer::TextRenderer>>,
    /// What the walk's enclosing nodes give a text leaf.
    text_state: Cell<TextState>,
    // One persistent mesh per grid size. Animated terrain (heights change every
    // frame) re-uploads its vertex buffer in place instead of rebuilding a fresh
    // GL mesh each frame; static terrain uploads exactly once. Keyed by
    // (rows, cols) — the stable identity of the mesh across frames.
    heightmaps: RefCell<HashMap<(u32, u32), geometry::HeightmapMesh>>,
    // One persistent 2D fill mesh per POINT COUNT, re-uploaded in place when the
    // points differ from what is loaded. Every `Sprite.circle` lowers to the same
    // unit ring plus a scale, so all circles share one mesh and upload nothing;
    // author-supplied polygons of the same vertex count share a mesh and each
    // re-uploads before its own draw.
    polygons: RefCell<HashMap<usize, geometry::PolygonMesh>>,
    // One GPU mesh per `Shape::Mesh` `Arc`, keyed by its address and freed at
    // the next frame's start once a frame passes undrawn (the instancing
    // cache's rule), so a hot-reloaded or removed part releases its buffers.
    meshes: RefCell<HashMap<usize, RetainedMesh>>,
    // One upload per `Model.skinned`/`Model.static` value, keyed by its id
    // and swept like `meshes`, so N nodes sharing a model upload it once.
    data_models: RefCell<HashMap<u64, RetainedModel>>,
    // One GL texture per `Texture.fromPixels` value, keyed by its id and
    // swept like `data_models`, so N nodes sharing it upload it once.
    pixel_textures: RefCell<HashMap<u64, RetainedTexture>>,
    // Frustum culling on (default) or off (`FUNCTOR_CULL=0`, or
    // `set_frustum_culling`), for A/B checks.
    cull: Cell<bool>,
    // Inside `Scene.cells` in a forward pass: the cells this eye sees
    // (`None`: all). `portal_hidden` is set inside a `Scene.inCells` whose
    // cells are all hidden; its leaves stay resident but draw nothing:
    // models and instanced nodes resolve (and acquire their buffer) then
    // return, meshes mark `used` then `culled()` says yes, and
    // primitives (shared, never swept) return at once. Terrain still draws.
    portal_visible: RefCell<Option<Vec<bool>>>,
    portal_hidden: Cell<bool>,
    // Drawing a frame seen through a `Frame.withPortal` opening: the eye is
    // not in that space, so its `Scene.cells` can't be walked from it.
    pub(crate) through_opening: Cell<bool>,
    // Inside `Scene.keepResident`: `portal_hidden` is set too, and terrain,
    // which a hidden cell still draws, is skipped.
    resident_only: Cell<bool>,
    // This frame's skinned poses, so the shadow pass, the forward pass and
    // both eyes evaluate each model node once. Cleared when a new frame id
    // begins; see `cached_pose_joints` for the key.
    poses: RefCell<HashMap<usize, CachedPose>>,
    // The external frame id whose main-pass shadow map is in the shadow FBO,
    // with its uniforms, so a stereo pair's second eye skips the shadow pass.
    // Any shadow pass clears it; see `renderer::render_frame_inner`.
    pub(crate) main_shadow: Cell<Option<(u64, Option<crate::ShadowUniforms>)>>,
    heightmap_pipeline: Arc<BuiltAssetPipeline<HeightmapData>>,
    terrain_decode_residency: RefCell<TerrainDecodeResidency>,
    terrain_requests: RefCell<BTreeSet<crate::terrain::TerrainSource>>,
    terrain_renderer: RefCell<TerrainRenderer>,
    terrain_frame_serial: Cell<u64>,
    // The frame id `begin_frame` last started — a lazily created instanced
    // renderer begins at it, so its first uploads count as this frame's.
    current_frame: Cell<u64>,
    // Render targets persist across frames/hot reloads, keyed by the target's
    // string id (the cross-frame identity). Buffers for ids a game stops
    // declaring are kept until exit — TODO: evict (a retained pass also pins
    // its scene and frame until then).
    render_targets: RefCell<HashMap<String, RenderTargetBuffers>>,
    // Changed retained target passes rendered in a frame id, `(frame, count)`:
    // one a frame, so several panes changing at once spread over frames.
    retained_renders: Cell<(u64, u32)>,
    // Targets a live web page fills (`Frame.withWebPage`): their own pass waits.
    web_page_targets: RefCell<HashSet<String>>,
    render_target_warned: RefCell<HashSet<String>>,
    fallback_texture: RefCell<Option<glow::Texture>>,
    // Clamped, unmipmapped sampling for lightmaps, whatever their texture's
    // own wrap and mips (an `Srgb` atlas is mipmapped and repeats).
    lightmap_sampler: Cell<Option<glow::Sampler>>,
    // Compiled-in textures, hydrated on first bind and kept for the process
    // lifetime like the fallback texture: they have no locator to evict by and
    // there is at most one per variant.
    builtin_textures: RefCell<HashMap<BuiltinTexture, glow::Texture>>,
    // Cubemap skyboxes, keyed by the joined six face paths. Like render
    // targets they persist across frames/hot reloads and are never evicted
    // (TODO). Faces decode through `raw_image_pipeline` (no GL hydration);
    // the cubemap uploads once when all six are ready.
    raw_image_pipeline: Arc<BuiltAssetPipeline<TextureData>>,
    skyboxes: RefCell<HashMap<String, SkyboxEntry>>,
    skybox_program: RefCell<PerView<(ShaderProgram, SkyboxUniforms)>>,
    // `Frame.withSkyGradient`'s program, built lazily like the skybox's.
    sky_gradient_program: RefCell<PerView<(ShaderProgram, SkyGradientUniforms)>>,
    // `Frame.withPortal`'s openings; created on first use.
    portal_mask: std::cell::OnceCell<crate::portal::PortalMask>,
    // The emulated passthrough room's program, built lazily like the skybox's.
    passthrough_room_program: RefCell<Option<(ShaderProgram, RoomUniforms)>>,
    // `Frame.withSurfaceGrid`'s fullscreen program, built lazily likewise.
    surface_grid_program: RefCell<Option<(ShaderProgram, GridUniforms)>>,
    room_occlusion_program: RefCell<Option<(ShaderProgram, OcclusionUniforms)>>,
    // The screen-space compositor's fullscreen-average program, built lazily on
    // first use and cached like the skybox program (docs/time-travel.md T5).
    composite_program: RefCell<Option<(ShaderProgram, CompositeUniforms)>>,
    // In-flight `Effect.preload` loads (B.5), kept by `drive_preloads` until
    // they settle, to report their `preloadThen` tokens.
    preloads: RefCell<Vec<PreloadEntry>>,
    // What the shell's output surface stores — declared ONCE at shell init via
    // `set_output_colorspace` and read by the renderer to derive the shader
    // epilogue's encode bit (see `crate::color_space`). Defaults to `NonSrgb`
    // (shader-encoded), the desktop/web surface.
    output_colorspace: Cell<crate::color_space::OutputColorspace>,
    // Whether the shell composites a real camera feed under the main pass
    // this frame (`set_passthrough_composited`); see `Frame.passthrough`.
    passthrough_composited: Cell<bool>,
    // `Xr.scene`'s environment depth: where the shell says it comes from, and
    // the stand-in room's rendered depth (`crate::environment_depth`).
    environment_depth_source: Cell<crate::environment_depth::EnvironmentDepthSource>,
    // The right eye while both are drawn at once (`set_other_eye`).
    other_eye: Cell<Option<OtherEye>>,
    // Its uniform block, made on first use.
    other_eye_buffer: std::cell::OnceCell<glow::Buffer>,
    pub(crate) stand_in_depth: RefCell<Option<crate::environment_depth::StandInDepth>>,
    // That depth read back to the CPU, carrying what each readback read.
    depth_readback: RefCell<Option<crate::depth_readback::DepthReadback<DepthCapture>>>,
    // `Xr.streamDepth`'s stream of those readbacks, the origins the operator
    // allows it besides loopback, and the world frame's epoch.
    depth_stream: RefCell<Option<crate::sensor_stream::SensorStreamer>>,
    depth_sender: RefCell<Option<crate::sensor_stream::SensorSender>>,
    sensor_upload_origins: RefCell<Vec<String>>,
    space_epoch: Cell<u64>,
    // `Xr.streamCamera`'s stream, and the stand-in room rendered as its
    // camera where the shell has none.
    camera_stream: RefCell<Option<crate::sensor_stream::SensorStreamer>>,
    camera_sender: RefCell<Option<crate::sensor_stream::SensorSender>>,
    emulated_camera: RefCell<Option<crate::camera_stream::EmulatedCamera>>,
    // The room fused from that depth while `Xr.scene` is on, and whether it
    // fuses on the render thread (`set_fusion_inline`).
    fused_room: RefCell<Option<crate::fused_room::FusedRoom>>,
    fusion_inline: Cell<bool>,
    // A `Physics.fusedRoom` body wants the room fused, drawn or not.
    fused_room_wanted: Cell<bool>,
}

/// What one environment depth readback read, and for whom.
#[derive(Clone, Copy)]
pub(crate) struct DepthCapture {
    view: crate::environment_depth::EnvironmentDepthView,
    space_epoch: u64,
    fuse: bool,
    stream: Option<crate::sensor_stream::StreamCapture>,
}

/// One in-flight `Effect.preload` target: the handle being driven plus every
/// `preloadThen` completion token waiting on its settlement. Deduped by
/// (kind, locator): re-preloading an in-flight asset merges into the existing
/// entry instead of growing the list — a game spamming preload of a stalled
/// URL each frame must not accumulate entries (or per-frame polls).
struct PreloadEntry {
    kind: crate::asset::preload::PreloadKind,
    locator: String,
    handle: PreloadHandle,
    tokens: Vec<u64>,
}

enum PreloadHandle {
    Model(Arc<AssetHandle<Model>>),
    /// Both upload spaces: a preload cannot know whether the texture will be
    /// sampled as color (sRGB pipeline) or as a normal map (linear pipeline).
    /// The linear decode starts only once the color load settles, so it reads
    /// the cached bytes instead of fetching a second time; it stays CPU-side
    /// until first sampled.
    Texture {
        color: Arc<AssetHandle<Texture2D>>,
        data: Option<Arc<AssetHandle<Texture2D>>>,
    },
}

/// First texture unit for terrain detail maps; must match the terrain
/// renderer's `DETAIL_TEXTURE_UNIT0` (unit 0 is the height texture).
const TERRAIN_DETAIL_UNIT0: u32 = 1;

/// Which decoded terrain sources to keep (`Used::keep`): as long as their
/// height textures, which a new decode replaces, but not every level/hot-reload
/// heightmap for the process lifetime.
#[derive(Default)]
struct TerrainDecodeResidency {
    epoch: u64,
    used: HashMap<String, Used>,
}

impl TerrainDecodeResidency {
    fn begin_epoch(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
    }

    fn mark<'a>(&mut self, locators: impl IntoIterator<Item = &'a str>) {
        for locator in locators {
            if let Some(used) = self.used.get_mut(locator) {
                used.mark(self.epoch);
            } else {
                self.used.insert(locator.to_string(), Used::at(self.epoch));
            }
        }
    }

    fn mark_source(
        &mut self,
        primary: &str,
        while_pending: &[String],
        primary_is_loading: bool,
        mut is_unsettled: impl FnMut(&str) -> bool,
    ) {
        self.mark(std::iter::once(primary));
        self.mark(
            while_pending
                .iter()
                .filter(|locator| primary_is_loading || is_unsettled(locator))
                .map(String::as_str),
        );
    }

    fn mark_unsettled(&mut self, locators: &[String], mut is_unsettled: impl FnMut(&str) -> bool) {
        self.mark(
            locators
                .iter()
                .filter(|locator| is_unsettled(locator))
                .map(String::as_str),
        );
    }

    fn evict_stale(&mut self, mut evict: impl FnMut(&str)) {
        let epoch = self.epoch;
        self.used.retain(|locator, used| {
            let recent = used.keep(epoch);
            if !recent {
                evict(locator);
            }
            recent
        });
    }
}

enum SkyboxEntry {
    /// Six pending face loads, in `SkyboxDescription::faces` order.
    Loading(Vec<Arc<AssetHandle<TextureData>>>),
    Ready(glow::Texture),
    /// A face failed to load or validate; warned once, never retried.
    Failed,
}

struct SkyboxUniforms {
    view_projection_loc: UniformLocation,
    skybox_loc: UniformLocation,
    output: crate::color_space::OutputEncodeUniform,
}

struct SkyGradientUniforms {
    // The fullscreen triangle has no vertex buffer, but core GL draws need a
    // bound vertex array.
    vao: glow::VertexArray,
    inverse_view_projection_loc: UniformLocation,
    horizon_loc: UniformLocation,
    zenith_loc: UniformLocation,
    output: crate::color_space::OutputEncodeUniform,
}

struct RoomUniforms {
    view_projection_loc: UniformLocation,
    eye_loc: UniformLocation,
    output: crate::color_space::OutputEncodeUniform,
}

/// `crate::surface_grid::DEPTH_WALK_GLSL`'s uniforms.
struct DepthWalkUniforms {
    depth_texture_loc: UniformLocation,
    depth_layer_loc: UniformLocation,
    depth_view_projection_loc: UniformLocation,
    depth_inverse_loc: UniformLocation,
    eye_inverse_loc: UniformLocation,
    eye_loc: UniformLocation,
}

impl DepthWalkUniforms {
    fn get(shader: &ShaderProgram, gl: &glow::Context) -> DepthWalkUniforms {
        DepthWalkUniforms {
            depth_texture_loc: shader.get_uniform_location(gl, "depthTexture"),
            depth_layer_loc: shader.get_uniform_location(gl, "depthLayer"),
            depth_view_projection_loc: shader.get_uniform_location(gl, "depthViewProjection"),
            depth_inverse_loc: shader.get_uniform_location(gl, "depthInverse"),
            eye_inverse_loc: shader.get_uniform_location(gl, "eyeInverse"),
            eye_loc: shader.get_uniform_location(gl, "eye"),
        }
    }

    /// Set the walk's uniforms and bind `depth` on unit 0; `None` (nothing
    /// set) when the camera or depth view is degenerate (no inverse).
    unsafe fn set(
        &self,
        shader: &ShaderProgram,
        gl: &glow::Context,
        depth: &crate::environment_depth::EnvironmentDepthView,
        eye_view_projection: &Matrix4<f32>,
        eye: [f32; 3],
    ) -> Option<()> {
        let eye_inverse = &eye_view_projection.invert()?;
        let depth_inverse = &depth.view_projection.invert()?;
        shader.set_uniform_1i(gl, &self.depth_texture_loc, 0);
        shader.set_uniform_1f(gl, &self.depth_layer_loc, depth.layer as f32);
        shader.set_uniform_matrix4(gl, &self.depth_view_projection_loc, &depth.view_projection);
        shader.set_uniform_matrix4(gl, &self.depth_inverse_loc, depth_inverse);
        shader.set_uniform_matrix4(gl, &self.eye_inverse_loc, eye_inverse);
        shader.set_uniform_vec3(gl, &self.eye_loc, &cgmath::Vector3::from(eye));
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D_ARRAY, Some(depth.texture));
        Some(())
    }
}

struct GridUniforms {
    walk: DepthWalkUniforms,
    cell_loc: UniformLocation,
    color_loc: UniformLocation,
    output: crate::color_space::OutputEncodeUniform,
}

struct OcclusionUniforms {
    walk: DepthWalkUniforms,
    eye_view_projection_loc: UniformLocation,
}

struct CompositeUniforms {
    /// `sampler2D uTex[MAX_COMPOSITE]` — one texture unit per input.
    tex_loc: UniformLocation,
    /// `float uWeight[MAX_COMPOSITE]` — the per-input blend weight.
    weight_loc: UniformLocation,
    output: crate::color_space::OutputEncodeUniform,
}

/// Resolve a model asset for drawing: the per-frame cache poll (which is ALSO
/// the liveness poll for `Asset.whilePending` chains, so it must run every
/// frame) followed by placeholder resolution. Shared by the ordinary Model
/// draw arm and the instanced-model arm so the two cannot drift. Also says
/// whether it is the loaded primary (not a placeholder or the fallback).
fn resolve_model_for_draw(
    render_context: &RenderContext,
    scene_context: &SceneContext,
    file: &str,
    while_pending: &[String],
) -> (Arc<Model>, bool) {
    let model: Arc<AssetHandle<Model>> = render_context
        .asset_cache
        .load_asset_with_pipeline(scene_context.model_pipeline.clone(), file);
    match crate::asset::resolve_while_pending_state(
        &render_context.asset_cache,
        &scene_context.model_pipeline,
        &model,
        while_pending,
    ) {
        crate::asset::WhilePendingState::Loaded(asset) => (asset, true),
        crate::asset::WhilePendingState::Loading(Some(asset)) => (asset, false),
        crate::asset::WhilePendingState::Loading(None) | crate::asset::WhilePendingState::Failed => {
            (model.fallback(), false)
        }
    }
}

/// Resolve a model node of either handle for drawing, with the name its
/// warnings use and whether `Scene.modelParts` applies to it (false for a
/// `whilePending` placeholder, whose parts are another model's: it draws
/// whole). Not for static data models, which `draw_static_model` draws.
fn resolve_handle_for_draw<'a>(
    render_context: &RenderContext,
    scene_context: &SceneContext,
    description: &'a ModelDescription,
) -> (Arc<Model>, &'a str, bool) {
    match &description.handle {
        ModelHandle::File(file) => {
            let (model, primary) = resolve_model_for_draw(
                render_context,
                scene_context,
                file,
                &description.while_pending,
            );
            if primary
                && !description.parts.is_empty()
                && render_context.render_pass != RenderPass::DepthOnly
            {
                warn_unknown_parts(scene_context, &model, description, file);
            }
            (model, file, primary)
        }
        ModelHandle::Data(data) => (scene_context.data_model(data), data.label(), true),
    }
}

/// Whether `mesh` draws under the node's `Scene.modelParts` selection;
/// `selected` is false for a placeholder (see `resolve_handle_for_draw`).
fn draws_mesh(
    description: &ModelDescription,
    selected: bool,
    mesh: &crate::model::ModelMesh,
) -> bool {
    !selected || description.draws_part(&mesh.part)
}

/// Warn once per name that a `Scene.modelParts` selection names no part of
/// the loaded model; such a name matches nothing.
fn warn_unknown_parts(
    scene_context: &SceneContext,
    model: &Model,
    description: &ModelDescription,
    file: &str,
) {
    for name in description.parts.iter().flatten() {
        if !model.meshes.iter().any(|mesh| mesh.part == *name) {
            scene_context.warn_once_with(&format!("model-part:{file}:{name}"), || {
                let mut parts: Vec<&str> = model.meshes.iter().map(|m| m.part.as_str()).collect();
                parts.dedup();
                format!(
                    "[scene] model \"{file}\" has no part named \"{name}\" — \
Scene.modelParts draws nothing for it (its parts: {}; Assets.<name>Parts has them typed)",
                    parts.join(", ")
                )
            });
        }
    }
}

/// Bind a model mesh's base color to unit 0: a data model's texture
/// through the asset cache (one load shared by every node; the checkerboard
/// stand-in until it lands, like `Scene.litTexture`), else the mesh's own.
fn bind_model_base_color(
    mesh: &crate::model::ModelMesh,
    render_context: &RenderContext,
    scene_context: &SceneContext,
) {
    match &mesh.texture {
        Some(texture) => material_description::bind_texture_description(
            texture,
            0,
            SpriteSampling::Linear,
            true,
            &scene_context.texture_pipeline,
            render_context,
            scene_context,
        ),
        None => mesh.base_color_texture.bind(0, render_context),
    }
}

/// Whether a rig has parts for the additive blend pass.
fn has_layers(description: &ModelDescription) -> bool {
    matches!(&description.handle, ModelHandle::Data(data) if data.has_layers())
}

/// Whether `mesh` draws now: a layer in the additive blend pass, the rest in
/// the others. Inside a blend material the whole model takes its pass.
fn draws_layer(ctx: &RenderContext, mesh: &crate::model::ModelMesh) -> bool {
    ctx.blend_inside.get() || mesh.layer.is_some() == ctx.blend_stage.is_some()
}

/// Draw a static data model: one draw per group with its base texture (and
/// the model's lightmap, its texture replaced by `lightmap_texture` if set),
/// or one draw of every triangle under a pass/debug `override_material`.
fn draw_static_model(
    render_context: &RenderContext,
    scene_context: &SceneContext,
    data: &crate::model::ModelData,
    lightmap_texture: Option<&TextureDescription>,
    matrix: &Matrix4<f32>,
    projection_matrix: &Matrix4<f32>,
    view_matrix: &Matrix4<f32>,
    override_material: Option<&dyn Material>,
) {
    let DataModelGpu::Static(mesh, bounds) = scene_context.data_model_gpu(data) else {
        unreachable!("a static model uploads a static mesh");
    };
    let source = data.source();
    let lightmap = source
        .lightmap
        .as_ref()
        .map(|lightmap| lightmap_texture.unwrap_or(&lightmap.texture));
    let gl = &render_context.gl;
    // Culled or hidden: its mesh (hydrated here, as a draw would) and the
    // pixel textures a draw would bind stay resident, uploaded now if new,
    // so turning back (or leaving `Scene.keepResident`) uploads nothing.
    if scene_context.culled(projection_matrix, view_matrix, matrix, &bounds) {
        mesh.hydrate(gl);
        for texture in source.groups.iter().filter_map(|g| g.texture.as_ref()) {
            scene_context.keep_texture(gl, texture, true);
        }
        // Without mips, as the lightmap draw below uploads it.
        if let Some(lightmap) = lightmap {
            scene_context.keep_texture(gl, lightmap, false);
        }
        return;
    }
    if let Some(material) = override_material {
        material.draw_opaque(render_context, projection_matrix, view_matrix, matrix, &[]);
        mesh.draw_range(gl, 0, source.triangles.len() as i32 * 3);
        return;
    }
    let whole = [crate::model::GroupSource {
        first: 0,
        count: source.triangles.len() as u32,
        texture: None,
        unlit: false,
        emissive: 0.0,
        layer: None,
    }];
    let groups = if source.groups.is_empty() {
        &whole[..]
    } else {
        &source.groups[..]
    };
    // The lightmap samples in its own colour space (a file one as sRGB),
    // through a sampler that clamps with no mips, so atlas rects never
    // bleed into each other.
    if let Some(lightmap) = lightmap {
        // Pixel lightmaps skip the mip chain the sampler would ignore.
        let pixels = match lightmap {
            TextureDescription::Data(pixels) => Some((pixels, &[][..])),
            TextureDescription::Layered { base, intensities } => Some((base, &intensities[..])),
            _ => None,
        };
        match pixels {
            Some((pixels, intensities)) => unsafe {
                // Select the unit BEFORE the lazy upload (it binds TEXTURE_2D).
                gl.active_texture(glow::TEXTURE3);
                let texture = scene_context.retained_texture(gl, pixels, intensities, false);
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            },
            None => material_description::bind_texture_description(
                lightmap,
                3,
                SpriteSampling::Linear,
                false,
                &scene_context.texture_pipeline,
                render_context,
                scene_context,
            ),
        }
        unsafe {
            gl.bind_sampler(3, Some(scene_context.lightmap_sampler(gl)));
            gl.active_texture(glow::TEXTURE0);
        }
    }
    let mut material = crate::material::StaticMaterial {
        lightmap: source.lightmap.as_ref().map(|l| {
            (l.scale, crate::color_space::srgb_to_linear3(l.floor))
        }),
    };
    material.initialize(render_context);
    material.draw_opaque(render_context, projection_matrix, view_matrix, matrix, &[]);
    for group in groups {
        if let Some(texture) = &group.texture {
            material_description::bind_texture_description(
                texture,
                0,
                SpriteSampling::Linear,
                true,
                &scene_context.texture_pipeline,
                render_context,
                scene_context,
            );
        }
        material.set_group(render_context, group.texture.is_some(), group.unlit, group.emissive);
        mesh.draw_range(gl, group.first as i32 * 3, group.count as i32 * 3);
    }
    if source.lightmap.is_some() {
        unsafe { gl.bind_sampler(3, None) };
    }
}

/// Re-upload each of `pixels`' layered images whose levels in `entry` differ
/// from `levels`, then record `levels`.
fn recompose(
    gl: &glow::Context,
    entry: &mut RetainedTexture,
    pixels: &crate::texture::PixelData,
    levels: &[f32],
) {
    unsafe { gl.bind_texture(glow::TEXTURE_2D, Some(entry.texture)) };
    let mut start = 0;
    for image in pixels.layers() {
        let range = start..start + image.layers.len();
        start = range.end;
        if entry.levels[range.clone()] == levels[range.clone()] {
            continue;
        }
        let block = crate::texture::compose_block(pixels, image, &levels[range]);
        unsafe {
            gl.tex_sub_image_2d(
                glow::TEXTURE_2D,
                0,
                block.x as i32,
                block.y as i32,
                block.width as i32,
                block.height as i32,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&block.rgba8)),
            );
        }
        crate::gpu_counters::gpu_counters().uploaded(block.rgba8.len());
    }
    // A mipmapped atlas's mips follow level 0.
    if entry.mipmapped {
        unsafe { gl.generate_mipmap(glow::TEXTURE_2D) };
    }
    entry.levels = levels.to_vec();
}

/// A pose evaluated this frame, with the inputs it is a pure function of.
struct CachedPose {
    // Pins the model, so its address cannot be reused while the entry lives.
    model: Arc<Model>,
    animation: Option<crate::anim::AnimExpr>,
    tts: f32,
    joints: Arc<[Matrix4<f32>]>,
    // The posed bounds of the parts `parts` selects, in model space
    // (`None`: unknown, draw).
    parts: Vec<Vec<String>>,
    bounds: Option<Aabb>,
}

impl CachedPose {
    /// Whether this entry was evaluated from exactly these inputs. A NaN in
    /// the expression never matches, so that node just re-evaluates.
    fn matches(
        &self,
        model: &Arc<Model>,
        animation: &Option<crate::anim::AnimExpr>,
        tts: f32,
        parts: &[Vec<String>],
    ) -> bool {
        Arc::ptr_eq(&self.model, model)
            && self.tts.to_bits() == tts.to_bits()
            && self.animation == *animation
            && self.parts == parts
    }
}

/// `model_pose_joints` and the posed bounds, memoized for the frame. Keyed by
/// the node's `ModelDescription` address, which is stable while the frame is drawn; a
/// hit must also match the model, expression, clock and part selection, so an
/// address reused within the frame (an `expand_instanced` temporary)
/// re-evaluates instead of aliasing another node's pose or bounds.
fn cached_pose_joints(
    render_context: &RenderContext,
    scene_context: &SceneContext,
    hydrated_model: &Arc<Model>,
    description: &ModelDescription,
    selected: bool,
    file: &str,
) -> (Arc<[Matrix4<f32>]>, Option<Aabb>) {
    let key = description as *const ModelDescription as usize;
    let tts = render_context.frame_time.tts;
    if let Some(cached) = scene_context.poses.borrow().get(&key) {
        if cached.matches(hydrated_model, &description.animation, tts, &description.parts) {
            return (cached.joints.clone(), cached.bounds);
        }
    }
    let joints: Arc<[Matrix4<f32>]> = model_pose_joints(
        render_context,
        scene_context,
        hydrated_model,
        &description.animation,
        file,
    )
    .into();
    // Only culling reads them; unselected parts don't count.
    let bounds = scene_context.cull.get().then(|| {
        hydrated_model
            .meshes
            .iter()
            .filter(|mesh| draws_mesh(description, selected, mesh))
            .try_fold(Aabb::empty(), |acc, mesh| Some(acc.union(&mesh.bounds.posed(&joints)?)))
    });
    let bounds = bounds.flatten();
    scene_context.poses.borrow_mut().insert(
        key,
        CachedPose {
            model: hydrated_model.clone(),
            animation: description.animation.clone(),
            tts,
            joints: joints.clone(),
            parts: description.parts.clone(),
            bounds,
        },
    );
    (joints, bounds)
}

/// Evaluate a skinned model's pose ONCE — the declarative `Scene.animate`
/// expression when attached (unknown clip/joint names warn once; a missing
/// clip contributes the bind pose, a missing joint is ignored), else the
/// zero-config default (the first clip auto-plays, looping on the game
/// clock). Shared by the ordinary Model draw arm and the instanced
/// shared-pose path, which uploads the result once for every copy.
fn model_pose_joints(
    render_context: &RenderContext,
    scene_context: &SceneContext,
    hydrated_model: &Arc<Model>,
    animation: &Option<crate::anim::AnimExpr>,
    file: &str,
) -> Vec<Matrix4<f32>> {
    crate::gpu_counters::gpu_counters().pose_evaluated();
    match animation {
        Some(expr) => crate::anim::skinning_transforms(hydrated_model, expr, &mut |warning| {
            let (key, message) = match warning {
                crate::anim::AnimWarning::MissingClip(name) => (
                    format!("anim-clip:{file}:{name}"),
                    format!(
                        "[anim] model \"{file}\" has no clip \
named \"{name}\" — rendering the bind pose (functor inspect or Model.inspect lists a model's clips)"
                    ),
                ),
                crate::anim::AnimWarning::MissingJoint(name) => (
                    format!("anim-joint:{file}:{name}"),
                    format!(
                        "[anim] model \"{file}\" has no joint \
named \"{name}\" — ignoring it (functor inspect or Model.inspect lists a model's joints)"
                    ),
                ),
                crate::anim::AnimWarning::InvalidChain { root, middle, end } => (
                    format!("anim-chain:{file}:{root}:{middle}:{end}"),
                    format!(
                        "[anim] model \"{file}\" joints \
\"{root}\" -> \"{middle}\" -> \"{end}\" are not a direct, non-degenerate \
two-bone chain — ignoring Anim.reach"
                    ),
                ),
                crate::anim::AnimWarning::NonUniformRootScale { root } => (
                    format!("anim-reach-scale:{file}:{root}"),
                    format!(
                        "[anim] model \"{file}\" root joint \
\"{root}\" has non-uniform scale — Anim.reach requires uniform root scale, \
so the reach is ignored"
                    ),
                ),
            };
            scene_context.warn_once(&key, &message);
        }),
        // Zero-config default: the first clip auto-plays, looping on the
        // game clock.
        None => crate::anim::default_skinning_transforms(
            &hydrated_model.skeleton,
            &hydrated_model.animations,
            render_context.frame_time.tts,
        ),
    }
}

/// A terrain texture's decode — the map itself, or a loaded `whilePending`
/// stand-in — or `None` while neither has loaded. Requests the load either way.
fn terrain_texture(
    render_context: &RenderContext,
    pipeline: &Arc<BuiltAssetPipeline<Texture2D>>,
    map: &crate::terrain::TerrainDetailTexture,
) -> Option<Arc<Texture2D>> {
    let asset = render_context
        .asset_cache
        .load_asset_with_pipeline(pipeline.clone(), &map.locator);
    match crate::asset::resolve_while_pending_state(
        &render_context.asset_cache,
        pipeline,
        &asset,
        &map.while_pending,
    ) {
        crate::asset::WhilePendingState::Loaded(texture)
        | crate::asset::WhilePendingState::Loading(Some(texture)) => Some(texture),
        _ => None,
    }
}

impl SceneContext {
    /// Drop every cached decode of `path` so the next draw reloads it from
    /// disk — asset hot-reload (pair with `AssetCache::evict` for the bytes).
    /// A skybox using the path as a face rebuilds too (its cache key is the
    /// six face paths joined with '\n'). GPU objects hydrated from the old
    /// decode are not freed (renderables have no Drop yet) — a dev-loop leak
    /// bounded by save count, the same class as the render-target TODO above.
    pub fn evict_asset(&self, path: &str) {
        self.model_pipeline.evict(path);
        self.texture_pipeline.evict(path);
        self.linear_texture_pipeline.evict(path);
        self.terrain_detail_pipeline.evict(path);
        self.terrain_colormap_pipeline.evict(path);
        self.terrain_normal_map_pipeline.evict(path);
        self.terrain_splat_pipeline.evict(path);
        self.raw_image_pipeline.evict(path);
        self.heightmap_pipeline.evict(path);
        // The new decode starts its own count.
        self.terrain_decode_residency.borrow_mut().used.remove(path);
        self.skyboxes
            .borrow_mut()
            .retain(|faces, _| !faces.split('\n').any(|face| face == path));
        self.terrain_materials
            .borrow_mut()
            .retain(|maps, _| !maps.split('\n').any(|map| map == path));
    }

    /// Free what superseded `?v=` URL versions hold (see
    /// [`AssetCache::sweep_superseded`]): their GPU objects, then every
    /// cached decode. Runs before the view draws, so nothing drawn this frame
    /// holds a deleted object; a released locator drawn again reloads. An
    /// instanced VAO set built over a released placeholder's buffers is
    /// rebuilt when its own model's buffers change, and forgotten with it.
    pub(crate) fn release_superseded(&self, gl: &glow::Context, asset_cache: &AssetCache) {
        // A built cubemap or terrain array never asks for its maps again:
        // while it is cached they count as in use (and so are never released).
        for maps in self.skyboxes.borrow().keys().chain(self.terrain_materials.borrow().keys()) {
            maps.split('\n').for_each(|map| asset_cache.note_request(map));
        }
        for path in asset_cache.sweep_superseded() {
            if let Some(model) = self.model_pipeline.get_opt(&path).and_then(|h| h.loaded()) {
                model.delete(gl);
            }
            if let Some(instanced) = self.instanced.borrow_mut().as_mut() {
                instanced.forget_model(gl, &instanced_renderer::ModelKey::File(path.clone()));
            }
            for pipeline in [
                &self.texture_pipeline,
                &self.linear_texture_pipeline,
                &self.terrain_detail_pipeline,
                &self.terrain_colormap_pipeline,
                &self.terrain_normal_map_pipeline,
                &self.terrain_splat_pipeline,
            ] {
                if let Some(handle) = pipeline.get_opt(&path) {
                    // The stand-in it drew while loading is its own, too.
                    handle.fallback().delete(gl);
                    if let Some(texture) = handle.loaded() {
                        texture.delete(gl);
                    }
                }
            }
            self.evict_asset(&path);
            // The polls above may have settled another pipeline's load of it.
            asset_cache.forget(&path);
        }
    }

    pub fn new() -> SceneContext {
        SceneContext {
            cube: RefCell::new(geometry::Cube::create()),
            sphere: RefCell::new(geometry::Sphere::create()),
            cylinder: RefCell::new(geometry::Cylinder::create()),
            quad: RefCell::new(geometry::Quad::create()),
            plane: RefCell::new(geometry::Plane::create()),
            instanced: RefCell::new(None),
            texts: RefCell::new(Vec::new()),
            text_renderer: RefCell::new(None),
            text_state: Cell::new(TextState::ROOT),
            heightmaps: RefCell::new(HashMap::new()),
            polygons: RefCell::new(HashMap::new()),
            meshes: RefCell::new(HashMap::new()),
            data_models: RefCell::new(HashMap::new()),
            pixel_textures: RefCell::new(HashMap::new()),
            cull: Cell::new(!matches!(
                std::env::var("FUNCTOR_CULL").as_deref(),
                Ok("0" | "off")
            )),
            portal_visible: RefCell::new(None),
            portal_hidden: Cell::new(false),
            through_opening: Cell::new(false),
            resident_only: Cell::new(false),
            poses: RefCell::new(HashMap::new()),
            main_shadow: Cell::new(None),
            heightmap_pipeline: asset::build_pipeline(Box::new(HeightmapPipeline)),
            terrain_decode_residency: RefCell::new(TerrainDecodeResidency::default()),
            terrain_requests: RefCell::new(BTreeSet::new()),
            terrain_renderer: RefCell::new(TerrainRenderer::default()),
            terrain_frame_serial: Cell::new(0),
            current_frame: Cell::new(0),
            texture_pipeline: asset::build_pipeline(Box::new(TexturePipeline { srgb: true })),
            linear_texture_pipeline: asset::build_pipeline(Box::new(TexturePipeline {
                srgb: false,
            })),
            terrain_detail_pipeline: asset::build_pipeline(Box::new(
                crate::asset::pipelines::TerrainDetailPipeline,
            )),
            terrain_colormap_pipeline: asset::build_pipeline(Box::new(
                crate::asset::pipelines::TerrainColormapPipeline,
            )),
            terrain_normal_map_pipeline: asset::build_pipeline(Box::new(
                crate::asset::pipelines::TerrainNormalMapPipeline,
            )),
            terrain_splat_pipeline: asset::build_pipeline(Box::new(
                crate::asset::pipelines::TerrainSplatPipeline,
            )),
            terrain_materials: RefCell::new(HashMap::new()),
            model_pipeline: asset::build_pipeline(Box::new(ModelPipeline)),
            render_targets: RefCell::new(HashMap::new()),
            retained_renders: Cell::new((0, 0)),
            web_page_targets: RefCell::new(HashSet::new()),
            render_target_warned: RefCell::new(HashSet::new()),
            fallback_texture: RefCell::new(None),
            lightmap_sampler: Cell::new(None),
            builtin_textures: RefCell::new(HashMap::new()),
            raw_image_pipeline: asset::build_pipeline(Box::new(RawImagePipeline)),
            skyboxes: RefCell::new(HashMap::new()),
            skybox_program: RefCell::new(PerView::new()),
            sky_gradient_program: RefCell::new(PerView::new()),
            portal_mask: std::cell::OnceCell::new(),
            passthrough_room_program: RefCell::new(None),
            surface_grid_program: RefCell::new(None),
            room_occlusion_program: RefCell::new(None),
            composite_program: RefCell::new(None),
            preloads: RefCell::new(Vec::new()),
            output_colorspace: Cell::new(crate::color_space::OutputColorspace::NonSrgb),
            passthrough_composited: Cell::new(false),
            environment_depth_source: Cell::new(Default::default()),
            other_eye: Cell::new(None),
            other_eye_buffer: std::cell::OnceCell::new(),
            stand_in_depth: RefCell::new(None),
            depth_readback: RefCell::new(None),
            depth_stream: RefCell::new(None),
            depth_sender: RefCell::new(None),
            sensor_upload_origins: RefCell::new(Vec::new()),
            space_epoch: Cell::new(0),
            camera_stream: RefCell::new(None),
            camera_sender: RefCell::new(None),
            emulated_camera: RefCell::new(None),
            fused_room: RefCell::new(None),
            // wasm has no threads.
            fusion_inline: Cell::new(cfg!(target_arch = "wasm32")),
            fused_room_wanted: Cell::new(false),
        }
    }

    /// Declare (once, at shell init) what the output surface `render_frame*`
    /// draws into stores. Desktop and web surfaces are non-sRGB
    /// (shader-encoded); the Quest eye swapchain is `SRGB8_ALPHA8`
    /// (hardware-encoded). The renderer derives every pass's encode bit from
    /// this — nothing else may (see `crate::color_space`).
    pub fn set_output_colorspace(&self, colorspace: crate::color_space::OutputColorspace) {
        self.output_colorspace.set(colorspace);
    }

    /// Declare (per frame, by a headset shell) whether a real camera feed is
    /// composited under the main pass. When it is, a passthrough frame's main
    /// pass clears to transparent black instead of the placeholder, so the
    /// eye buffer's alpha reveals the feed. Defaults to false (desktop/web).
    pub fn set_passthrough_composited(&self, composited: bool) {
        self.passthrough_composited.set(composited);
    }

    pub fn passthrough_composited(&self) -> bool {
        self.passthrough_composited.get()
    }

    /// Draw both eyes at once from the next main pass on: it draws the left
    /// eye, and this moves it to the right.
    /// The bound framebuffer must have two views, and the frame pass
    /// [`crate::multiview::supports`]. `None` (the default) draws one view.
    pub fn set_other_eye(&self, other_eye: Option<OtherEye>) {
        self.other_eye.set(other_eye);
    }

    pub(crate) fn other_eye(&self) -> Option<OtherEye> {
        self.other_eye.get()
    }

    /// Hand `other_eye` to every program built for both eyes.
    pub(crate) fn bind_other_eye(&self, gl: &glow::Context, other_eye: &OtherEye) {
        let counters = crate::gpu_counters::gpu_counters();
        let buffer = *self.other_eye_buffer.get_or_init(|| {
            counters.buffer_created();
            unsafe { gl.create_buffer() }.expect("other-eye uniforms")
        });
        let block = other_eye.block();
        let bytes = crate::terrain_renderer::slice_bytes(&block);
        counters.uploaded(bytes.len());
        unsafe {
            // Binding point 0, a program's default.
            gl.bind_buffer_base(glow::UNIFORM_BUFFER, 0, Some(buffer));
            gl.buffer_data_u8_slice(glow::UNIFORM_BUFFER, bytes, glow::STREAM_DRAW);
        }
    }

    /// Declare (before each main pass) where `Xr.scene`'s environment depth
    /// comes from: a headset's depth image for the eye being rendered, or the
    /// frame's stand-in room. Defaults to none.
    pub fn set_environment_depth_source(
        &self,
        source: crate::environment_depth::EnvironmentDepthSource,
    ) {
        self.environment_depth_source.set(source);
    }

    pub fn environment_depth_source(&self) -> crate::environment_depth::EnvironmentDepthSource {
        self.environment_depth_source.get()
    }

    /// Fuse the room on the render thread, so frame N always shows the same
    /// mesh — for deterministic captures. Set before the first depth frame.
    pub fn set_fusion_inline(&self, inline: bool) {
        self.fusion_inline.set(inline);
    }

    /// Whether the room fuses on the render thread (deterministic runs, wasm).
    pub fn fusion_inline(&self) -> bool {
        self.fusion_inline.get()
    }

    /// Fuse the room even where no frame draws it: a `Physics.fusedRoom` body
    /// collides with it.
    pub fn set_fused_room_wanted(&self, wanted: bool) {
        self.fused_room_wanted.set(wanted);
    }

    /// The fused room's meshes for `Physics.fusedRoom` (`None` before it
    /// exists): the same `Arc` until they change.
    pub fn fused_room_meshes(&self) -> Option<std::sync::Arc<crate::physics::RoomMeshes>> {
        self.fused_room
            .borrow_mut()
            .as_mut()
            .map(|room| room.room_meshes())
    }

    /// Read this main pass's environment depth back every few frames for
    /// the fused room and the depth stream. The room is created on the first
    /// frame that draws it (`requested`) or a `Physics.fusedRoom` body wants
    /// it and fused from then on while `Xr.scene` is on; it and the readback
    /// are dropped when it goes off.
    pub(crate) fn read_back_environment_depth(
        &self,
        gl: &glow::Context,
        shader_version: &str,
        view: Option<crate::environment_depth::EnvironmentDepthView>,
        requested: bool,
    ) {
        let mut room = self.fused_room.borrow_mut();
        let mut readback = self.depth_readback.borrow_mut();
        let mut stream = self.depth_stream.borrow_mut();
        if self.environment_depth_source() == crate::environment_depth::EnvironmentDepthSource::None
        {
            if let Some(room) = room.take() {
                room.delete(gl);
            }
            if let Some(readback) = readback.take() {
                readback.delete(gl);
            }
            return;
        }
        if room.is_none() && (requested || self.fused_room_wanted.get()) {
            *room = Some(crate::fused_room::FusedRoom::new(self.fusion_inline.get()));
        }
        if room.is_none() && stream.is_none() {
            if let Some(readback) = readback.take() {
                readback.delete(gl);
            }
            return;
        }
        let readback =
            readback.get_or_insert_with(|| crate::depth_readback::DepthReadback::new(gl, shader_version));
        let frame = self.current_frame.get();
        // Asked every pass, so a stereo pair's second eye never starts one.
        let can_start = readback.can_start(frame);
        if let Some(view) = view.filter(|_| can_start) {
            let capture = DepthCapture {
                view,
                space_epoch: self.space_epoch.get(),
                fuse: room.is_some(),
                stream: stream.as_mut().and_then(|stream| stream.capture()),
            };
            if capture.fuse || capture.stream.is_some() {
                readback.start(gl, &mut **self.quad.borrow_mut(), view, capture);
            }
        }
        // Inline: read now. Threaded: only once the GPU is done, so the
        // render thread never waits.
        if let Some((mut rgba, capture)) = readback.poll(gl, self.fusion_inline.get()) {
            // A recentre since the capture: its pixels belong to the old room.
            let room = room
                .as_mut()
                .filter(|_| capture.fuse && capture.space_epoch == self.space_epoch.get());
            if let (Some(stream), Some(stream_capture)) = (stream.as_mut(), capture.stream) {
                let pixels = match room {
                    Some(_) => rgba.clone(),
                    None => std::mem::take(&mut rgba),
                };
                stream.send(stream_capture, move || pixels, |ids| {
                    let header = crate::depth_frame::header(
                        &capture.view,
                        capture.space_epoch,
                        stream_capture.steady_ns,
                        ids,
                    );
                    serde_json::to_vec(&header).expect("a depth frame header serializes")
                });
            }
            if let Some(room) = room {
                room.fuse(rgba, capture.view.view_projection);
            }
        }
        if let Some(room) = room.as_mut() {
            room.drain();
        }
    }

    /// Follow `settings`' `Xr.streamDepth`: `None` stops streaming; new
    /// settings start a new stream. Frames upload only while `live` — not
    /// paused, scrubbing or replaying.
    pub fn set_depth_stream(
        &self,
        settings: Option<&crate::runtime_settings::SensorStreamSettings>,
        live: bool,
    ) {
        crate::sensor_stream::follow(
            &mut self.depth_stream.borrow_mut(),
            &mut self.depth_sender.borrow_mut(),
            "depth",
            "Xr.streamDepth",
            crate::depth_frame::CONTENT_TYPE,
            settings,
            &self.sensor_upload_origins.borrow(),
            live,
        );
    }

    /// Follow `settings`' `Xr.streamCamera` as [`Self::set_depth_stream`]
    /// does `Xr.streamDepth`.
    pub fn set_camera_stream(
        &self,
        settings: Option<&crate::runtime_settings::SensorStreamSettings>,
        live: bool,
    ) {
        crate::sensor_stream::follow(
            &mut self.camera_stream.borrow_mut(),
            &mut self.camera_sender.borrow_mut(),
            "camera",
            "Xr.streamCamera",
            crate::camera_frame::CONTENT_TYPE,
            settings,
            &self.sensor_upload_origins.borrow(),
            live,
        );
    }

    /// `GET /state.passthrough.camera`: present while `settings` asks for a
    /// camera stream.
    pub fn camera_stream_state(&self) -> Option<crate::runtime_settings::SensorStreamState> {
        self.camera_stream.borrow().as_ref().map(|stream| stream.state())
    }

    /// Whether a camera stream exists and its destination was not refused:
    /// a shell runs its camera only then.
    pub fn camera_stream_accepts_frames(&self) -> bool {
        self.camera_stream
            .borrow()
            .as_ref()
            .is_some_and(|stream| stream.accepts_frames())
    }

    /// A shell with a passthrough camera: a frame to send now, if the camera
    /// stream is live and one is due.
    pub fn camera_capture(&self) -> Option<crate::sensor_stream::StreamCapture> {
        self.camera_stream.borrow_mut().as_mut()?.capture()
    }

    /// Queue `capture`'s device frame, its `payload` built on the sender
    /// thread; `stream`, `seq` and `space_epoch` are filled in here.
    pub fn send_camera_frame(
        &self,
        capture: crate::sensor_stream::StreamCapture,
        mut header: crate::camera_frame::CameraFrameHeader,
        payload: impl FnOnce() -> Vec<u8> + Send + 'static,
    ) {
        let mut stream = self.camera_stream.borrow_mut();
        let Some(stream) = stream.as_mut() else {
            return;
        };
        header.space_epoch = self.space_epoch.get();
        stream.send(capture, payload, |ids| {
            header.stream = ids.stream;
            header.seq = ids.seq;
            serde_json::to_vec(&header).expect("a camera frame header serializes")
        });
    }

    /// A shell without a passthrough camera, once per frame after its main
    /// pass: stream `frame`'s stand-in room as seen from `camera` (the view)
    /// through [`crate::camera_stream::EMULATED_INTRINSICS`].
    pub fn stream_emulated_camera(
        &self,
        gl: &glow::Context,
        shader_version: &str,
        asset_cache: Arc<AssetCache>,
        frame: &crate::Frame,
        camera: &crate::Camera,
        frame_time: crate::FrameTime,
    ) {
        // Send what finished; decide, with the cells' borrows released
        // before the render below re-enters `self`.
        let capture = {
            let mut stream = self.camera_stream.borrow_mut();
            let mut emulated = self.emulated_camera.borrow_mut();
            let Some(stream) = stream.as_mut() else {
                if let Some(emulated) = emulated.take() {
                    emulated.delete(gl);
                }
                return;
            };
            if let Some(emulated) = emulated.as_mut() {
                emulated.poll(gl, stream);
            }
            if emulated.as_ref().is_some_and(|e| e.busy()) {
                return;
            }
            match stream.capture() {
                Some(capture) => capture,
                None => return,
            }
        };
        let mut emulated = self
            .emulated_camera
            .take()
            .unwrap_or_else(|| crate::camera_stream::EmulatedCamera::new(gl));
        emulated.start(gl, capture, camera.view_matrix(), self.space_epoch.get(), |projection| {
            crate::renderer::render_stand_in_view(
                gl,
                shader_version,
                asset_cache,
                self,
                frame,
                camera,
                projection,
                frame_time,
                crate::camera_stream::EMULATED_WIDTH,
                crate::camera_stream::EMULATED_HEIGHT,
            )
        });
        *self.emulated_camera.borrow_mut() = Some(emulated);
    }

    /// The origins besides loopback `Xr.streamDepth` and `Xr.streamCamera`
    /// may upload to (`--allow-sensor-upload`), in
    /// [`crate::sensor_stream::parse_origin`]'s form. Set before the first stream.
    pub fn set_sensor_upload_origins(&self, origins: Vec<String>) {
        *self.sensor_upload_origins.borrow_mut() = origins;
    }

    /// `GET /state.xr.stream`: present while `settings` asks for a stream.
    pub fn depth_stream_state(&self) -> Option<crate::runtime_settings::SensorStreamState> {
        self.depth_stream.borrow().as_ref().map(|stream| stream.state())
    }

    /// Forget the fused room — for a shell whose depth-to-world mapping just
    /// changed (a recentred rig), where the old mesh no longer lines up.
    /// Streamed frames count it as a new `space_epoch`.
    pub fn reset_fused_room(&self, gl: &glow::Context) {
        self.space_epoch.set(self.space_epoch.get() + 1);
        if let Some(room) = self.fused_room.borrow_mut().take() {
            room.delete(gl);
        }
    }

    /// `GET /state.xr.mesh`: the fused room so far (zeros before it exists).
    pub fn fused_room_state(&self) -> crate::runtime_settings::FusedMeshState {
        self.fused_room
            .borrow()
            .as_ref()
            .map(|room| room.state())
            .unwrap_or_default()
    }

    /// Draw the fused room's meshes with `grid`'s lines, blended over what is
    /// drawn and depth-tested against it (`Frame.withFusedRoom`).
    /// `over_stand_in` nudges it toward the eye, to win the depth test against
    /// the stand-in room it was fused from.
    pub(crate) fn draw_fused_room(
        &self,
        render_context: &RenderContext,
        grid: crate::surface_grid::SurfaceGrid,
        projection_matrix: &Matrix4<f32>,
        view_matrix: &Matrix4<f32>,
        over_stand_in: bool,
    ) {
        let mut slot = self.fused_room.borrow_mut();
        let Some((scene, material)) = slot
            .as_mut()
            .and_then(|room| {
                room.drawable(render_context, grid, if over_stand_in { 0.02 } else { 0.0 })
            })
        else {
            return;
        };
        let gl = render_context.gl;
        let render = || {
            scene.render(
                render_context,
                self,
                &Matrix4::identity(),
                projection_matrix,
                view_matrix,
                &material,
            )
        };
        // Depth first, then only the nearest surface's lines: blending in
        // chunk order would let a farther line show through a nearer surface
        // drawn after it.
        unsafe { gl.color_mask(false, false, false, false) };
        render();
        unsafe {
            gl.color_mask(true, true, true, true);
            gl.depth_func(glow::LEQUAL);
            gl.depth_mask(false);
            gl.enable(glow::BLEND);
            gl.blend_func_separate(
                glow::SRC_ALPHA,
                glow::ONE_MINUS_SRC_ALPHA,
                glow::ONE,
                glow::ONE_MINUS_SRC_ALPHA,
            );
        }
        render();
        unsafe {
            gl.disable(glow::BLEND);
            gl.depth_mask(true);
            gl.depth_func(glow::LESS);
        }
    }

    /// The stand-in room's depth image so far, as `(width, height, passes)` —
    /// zeros until one renders (`/state.xr.depth` on desktop and web).
    pub fn stand_in_depth_stats(&self) -> (u32, u32, u64) {
        self.stand_in_depth
            .borrow()
            .as_ref()
            .map_or((0, 0, 0), |depth| (depth.width, depth.height, depth.frames))
    }

    /// Whether caller-framebuffer passes need the shader epilogue's
    /// linear→sRGB encode (true = the declared surface is non-sRGB).
    pub fn output_srgb_encode(&self) -> bool {
        self.output_colorspace.get() == crate::color_space::OutputColorspace::NonSrgb
    }

    /// Start a rendered frame for the frame-retained GPU caches (terrain,
    /// instance buffers). `external_frame` lets a stereo pair share one id.
    pub(crate) fn begin_frame(&self, gl: &glow::Context, external_frame: Option<u64>) {
        let frame = external_frame.unwrap_or_else(|| {
            let next = self.terrain_frame_serial.get().wrapping_add(1);
            self.terrain_frame_serial.set(next);
            next
        });
        // A stereo pair shares one id, so both eyes sum into one frame.
        if frame != self.current_frame.get() {
            crate::gpu_counters::gpu_counters().begin_skinned_frame();
            crate::gpu_counters::gpu_counters().begin_uniform_frame();
            crate::gpu_counters::gpu_counters().begin_cull_frame();
            self.poses.borrow_mut().clear();
        }
        self.current_frame.set(frame);
        self.terrain_renderer.borrow_mut().begin_frame(gl, frame);
        if let Some(instanced) = self.instanced.borrow_mut().as_mut() {
            instanced.begin_frame(gl, frame);
        }
        let mut meshes = self.meshes.borrow_mut();
        let stale: Vec<usize> = meshes
            .iter()
            .filter(|(_, entry)| !entry.used.keep(frame))
            .map(|(key, _)| *key)
            .collect();
        for key in stale {
            if let Some(entry) = meshes.remove(&key) {
                entry.gpu.delete(gl);
            }
        }
        let mut data_models = self.data_models.borrow_mut();
        let mut instanced = self.instanced.borrow_mut();
        data_models.retain(|id, entry| {
            let keep = entry.used.keep(frame);
            if !keep {
                if let Some(instanced) = instanced.as_mut() {
                    instanced.forget_model(gl, &instanced_renderer::ModelKey::Data(*id));
                }
                match &entry.gpu {
                    DataModelGpu::Skinned(model) => model.delete(gl),
                    DataModelGpu::Static(mesh, _) => mesh.delete(gl),
                }
            }
            keep
        });
        self.pixel_textures.borrow_mut().retain(|_, entry| {
            let keep = entry.used.keep(frame);
            if !keep {
                unsafe { gl.delete_texture(entry.texture) };
                crate::gpu_counters::gpu_counters().texture_deleted();
            }
            keep
        });
    }

    /// The GL texture for `pixels`, uploaded on first use this residency.
    /// Wrap and filtering are set here, from its colour space: `Srgb` is
    /// mipmapped and repeats, `Linear` is clamped with no mips.
    /// A layered atlas binds as its base (every layer at 0).
    pub fn pixel_texture(
        &self,
        gl: &glow::Context,
        pixels: &crate::texture::PixelData,
    ) -> glow::Texture {
        self.layered_texture(gl, pixels, &[])
    }

    /// The GL texture for `base` with its layers at `intensities`. It shares `base`'s one GPU copy: only images whose levels differ
    /// from what that copy holds are recomposed and uploaded, so unchanged
    /// intensities upload nothing.
    pub fn layered_texture(
        &self,
        gl: &glow::Context,
        pixels: &crate::texture::PixelData,
        intensities: &[(f64, f32)],
    ) -> glow::Texture {
        self.retained_texture(gl, pixels, intensities, true)
    }

    /// `layered_texture`, building an `Srgb` texture's mips only when `mips`.
    /// Lightmaps pass false: their sampler never reads mips, so a texture
    /// drawn only as a lightmap allocates no mip chain.
    fn retained_texture(
        &self,
        gl: &glow::Context,
        pixels: &crate::texture::PixelData,
        intensities: &[(f64, f32)],
        mips: bool,
    ) -> glow::Texture {
        use crate::asset::RenderableAsset;
        let frame = self.current_frame.get();
        let counters = crate::gpu_counters::gpu_counters();
        let srgb = pixels.color_space() == crate::texture::ColorSpace::Srgb;
        let options = crate::texture::TextureOptions {
            wrap: srgb,
            linear: true,
            mipmap: srgb && mips,
            srgb,
            ..Default::default()
        };
        let mut textures = self.pixel_textures.borrow_mut();
        let entry = match textures.entry(pixels.id()) {
            std::collections::hash_map::Entry::Occupied(e) => {
                counters.cache_hit();
                e.into_mut()
            }
            std::collections::hash_map::Entry::Vacant(e) => {
                counters.cache_miss();
                e.insert(RetainedTexture {
                    texture: pixels.texture_data().hydrate(gl, &options),
                    used: Used::at(frame),
                    levels: vec![0.0; pixels.layers().iter().map(|i| i.layers.len()).sum()],
                    // Not this frame: the first composition isn't a second.
                    composed_frame: frame.wrapping_sub(1),
                    mipmapped: options.mipmap,
                })
            }
        };
        entry.used.mark(frame);
        if !pixels.layers().is_empty() {
            let levels = crate::texture::layer_levels(pixels.layers(), intensities);
            if levels != entry.levels {
                if entry.composed_frame == frame {
                    self.warn_once_with(&format!("layers-{}", pixels.id()), || {
                        format!(
                            "[texture] one layered atlas bound at two intensities in a \
frame: correct, but each bind re-uploads (atlas {})",
                            pixels.id()
                        )
                    });
                }
                recompose(gl, entry, pixels, &levels);
                entry.composed_frame = frame;
            }
        }
        // First uploaded as a lightmap, now drawn as an albedo: build the
        // mips (and anisotropy) it would have had, so the result doesn't
        // depend on draw order. After `recompose`, so they derive once.
        if options.mipmap && !entry.mipmapped {
            unsafe {
                gl.bind_texture(glow::TEXTURE_2D, Some(entry.texture));
                crate::texture::build_mips(gl, options.anisotropy);
                let min_filter = crate::texture::min_filter(true, true);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, min_filter as i32);
            }
            entry.mipmapped = true;
        }
        entry.texture
    }

    /// The GPU side of `data`, built on first use this residency.
    fn data_model_gpu(&self, data: &crate::model::ModelData) -> DataModelGpu {
        let frame = self.current_frame.get();
        let counters = crate::gpu_counters::gpu_counters();
        let mut models = self.data_models.borrow_mut();
        let entry = match models.entry(data.id()) {
            std::collections::hash_map::Entry::Occupied(e) => {
                counters.cache_hit();
                e.into_mut()
            }
            std::collections::hash_map::Entry::Vacant(e) => {
                counters.cache_miss();
                let gpu = if data.is_static() {
                    DataModelGpu::Static(Arc::new(data.to_static_mesh()), data.triangle_bounds())
                } else {
                    DataModelGpu::Skinned(Arc::new(data.to_model()))
                };
                e.insert(RetainedModel {
                    gpu,
                    used: Used::at(frame),
                })
            }
        };
        entry.used.mark(frame);
        entry.gpu.clone()
    }

    /// The drawable model for a skinned `data`.
    fn data_model(&self, data: &crate::model::ModelData) -> Arc<Model> {
        match self.data_model_gpu(data) {
            DataModelGpu::Skinned(model) => model,
            DataModelGpu::Static(..) => unreachable!("static models draw by draw_static_model"),
        }
    }

    /// Keep `texture`'s pixel texture resident without binding it, for a
    /// culled or hidden draw: marked used, or uploaded (at its layer
    /// intensities, with mips only if `mips`) if it isn't on the GPU yet.
    /// An `Srgb` one uploaded as a lightmap gains its mips here when kept as
    /// an albedo, as a bind would. File textures aren't swept.
    fn keep_texture(&self, gl: &glow::Context, texture: &TextureDescription, mips: bool) {
        let (pixels, intensities) = match texture {
            TextureDescription::Data(pixels) => (pixels, &[][..]),
            TextureDescription::Layered { base, intensities } => (base, &intensities[..]),
            _ => return,
        };
        let srgb = pixels.color_space() == crate::texture::ColorSpace::Srgb;
        if let Some(entry) = self.pixel_textures.borrow_mut().get_mut(&pixels.id()) {
            entry.used.mark(self.current_frame.get());
            if !(mips && srgb && !entry.mipmapped) {
                return;
            }
        }
        // The upload rebinds the active unit; an enclosing textured material
        // bound it once for its whole subtree, so put that binding back.
        unsafe {
            let bound = gl.get_parameter_texture(glow::TEXTURE_BINDING_2D);
            self.retained_texture(gl, pixels, intensities, mips);
            gl.bind_texture(glow::TEXTURE_2D, bound);
        }
    }

    /// Keep a skinned data model's pixel textures resident, for a hidden
    /// node that returns before binding it.
    fn keep_model_texture(&self, gl: &glow::Context, handle: &ModelHandle) {
        if let ModelHandle::Data(data) = handle {
            let source = data.source();
            for texture in source.texture.iter().chain(source.groups.iter().filter_map(|g| g.texture.as_ref())) {
                self.keep_texture(gl, texture, true);
            }
        }
    }

    /// Turn frustum culling on or off (on by default).
    pub fn set_frustum_culling(&self, on: bool) {
        self.cull.set(on);
    }

    /// Whether a draw of `bounds` under `projection * view * world` can be
    /// skipped, counting the test. Callers still mark the draw's GPU
    /// resources used, so a culled node stays resident.
    pub(crate) fn culled(
        &self,
        projection: &Matrix4<f32>,
        view: &Matrix4<f32>,
        world: &Matrix4<f32>,
        bounds: &Aabb,
    ) -> bool {
        if self.portal_hidden.get() {
            return true;
        }
        if !self.cull.get() {
            return false;
        }
        let clip = projection * view * world;
        // Both eyes at once: outside each of them.
        let culled = cull::outside(&clip, bounds)
            && self.other_eye().is_none_or(|other| cull::outside(&(other.clip * clip), bounds));
        crate::gpu_counters::gpu_counters().cull_tested(culled);
        culled
    }

    /// The cells visible through portals from this pass's eye, for a
    /// `Scene.cells` node at `world`. `None` (draw all) with culling off,
    /// for an orthographic view (no eye point), through an opening
    /// (`through_opening`), or with the eye in no cell and no exterior portal.
    fn walk_cells(
        &self,
        cells: &crate::cells::Cells,
        projection: &Matrix4<f32>,
        view: &Matrix4<f32>,
        world: &Matrix4<f32>,
    ) -> Option<Vec<bool>> {
        if !self.cull.get() || projection.w.w != 0.0 || self.through_opening.get() {
            return None;
        }
        let view_world = view * world;
        let eye = view_world.invert()?.w.truncate();
        let walk = cells.visible(eye, &(projection * view_world));
        crate::gpu_counters::gpu_counters().cells_walked(&walk, cells.len());
        walk.cells
    }

    /// The instanced renderer, created on first use.
    fn instanced_renderer(&self, ctx: &RenderContext) -> std::cell::RefMut<'_, InstancedRenderer> {
        std::cell::RefMut::map(self.instanced.borrow_mut(), |slot| {
            slot.get_or_insert_with(|| {
                let mut renderer = InstancedRenderer::new();
                renderer.begin_frame(ctx.gl, self.current_frame.get());
                renderer
            })
        })
    }

    /// The shell's per-frame preload step (B.5): turn this frame's
    /// `Effect.preload` commands (from `GameProducer::preload_drain_commands`)
    /// into cache loads, and POLL every load in flight, preloaded or drawn,
    /// until it settles — futures advance only when polled, and an unpolled
    /// load would strand in `Sub.assets`' total. Returns the `preloadThen`
    /// tokens that settled this frame (loaded or failed), for the shell to
    /// report via `GameProducer::preload_push_settled`. Once `draw` starts
    /// referencing a warmed asset it hits the same cached handle.
    pub fn drive_preloads(
        &self,
        asset_cache: &Arc<AssetCache>,
        commands: Vec<crate::asset::preload::PreloadCommand>,
    ) -> Vec<u64> {
        self.terrain_decode_residency.borrow_mut().begin_epoch();
        self.capture_terrain_requests();
        self.drive_terrain_requests(asset_cache);
        self.drive_loads();
        self.terrain_decode_residency
            .borrow_mut()
            .evict_stale(|locator| self.heightmap_pipeline.evict(locator));
        use crate::asset::preload::PreloadKind;
        let mut preloads = self.preloads.borrow_mut();
        for cmd in commands {
            if let Some(entry) = preloads
                .iter_mut()
                .find(|e| e.kind == cmd.kind && e.locator == cmd.locator)
            {
                // Already in flight: merge (the cache would hand back the
                // same handle anyway); just accumulate the completion token.
                if let Some(token) = cmd.token.filter(|token| !entry.tokens.contains(token)) {
                    entry.tokens.push(token);
                    if entry.tokens.len() > crate::asset::preload::TOKENS_PER_TARGET_CAP {
                        entry.tokens.remove(0);
                    }
                }
                continue;
            }
            let handle = match cmd.kind {
                PreloadKind::Model => PreloadHandle::Model(
                    asset_cache.load_asset_with_pipeline(self.model_pipeline.clone(), &cmd.locator),
                ),
                PreloadKind::Texture => PreloadHandle::Texture {
                    color: asset_cache
                        .load_asset_with_pipeline(self.texture_pipeline.clone(), &cmd.locator),
                    data: None,
                },
            };
            preloads.push(PreloadEntry {
                kind: cmd.kind,
                locator: cmd.locator,
                handle,
                tokens: cmd.token.into_iter().collect(),
            });
        }
        let mut settled = Vec::new();
        preloads.retain_mut(|entry| {
            let still_loading = match &mut entry.handle {
                PreloadHandle::Model(handle) => {
                    matches!(handle.poll_state(), AssetPollState::Loading)
                }
                PreloadHandle::Texture { color, data } => match color.poll_state() {
                    AssetPollState::Loading => true,
                    // Bytes are cached now: the linear decode costs no fetch.
                    AssetPollState::Loaded(_) => {
                        let data = data.get_or_insert_with(|| {
                            asset_cache.load_asset_with_pipeline(
                                self.linear_texture_pipeline.clone(),
                                &entry.locator,
                            )
                        });
                        matches!(data.poll_state(), AssetPollState::Loading)
                    }
                    _ => false,
                },
            };
            if still_loading {
                return true;
            }
            settled.append(&mut entry.tokens);
            false
        });
        settled
    }

    /// Advance every asset load in flight, drawn this frame or not.
    fn drive_loads(&self) {
        self.model_pipeline.drive_loads();
        self.texture_pipeline.drive_loads();
        self.linear_texture_pipeline.drive_loads();
        self.terrain_detail_pipeline.drive_loads();
        self.terrain_colormap_pipeline.drive_loads();
        self.terrain_normal_map_pipeline.drive_loads();
        self.terrain_splat_pipeline.drive_loads();
        self.raw_image_pipeline.drive_loads();
        self.heightmap_pipeline.drive_loads();
    }

    /// Claim terrain hydration requests emitted by the producer that just ran.
    /// Multi-producer shells call this immediately after each producer callback
    /// so the process-global request queue cannot be attributed to a different
    /// instance on the next frame. Single-producer shells can rely on
    /// [`Self::drive_preloads`] calling it for them.
    pub fn capture_terrain_requests(&self) {
        self.terrain_requests
            .borrow_mut()
            .extend(crate::terrain::take_heightmap_requests());
    }

    /// Queue terrain hydration requests a producer on ANOTHER thread emitted
    /// (they arrive in `sim_driver::SimSnapshot::terrain_requests`), for the
    /// next [`Self::drive_preloads`].
    pub fn queue_terrain_requests(&self, requests: Vec<crate::terrain::TerrainSource>) {
        self.terrain_requests.borrow_mut().extend(requests);
    }

    /// Whether any preload or terrain hydration is still in flight.
    pub fn has_pending_loads(&self) -> bool {
        !self.preloads.borrow().is_empty() || !self.terrain_requests.borrow().is_empty()
    }

    /// Clone the logical terrain hydration queue for a whole-shell snapshot.
    ///
    /// Asset handles remain cache-owned and warm across a seek; restoring this
    /// plain descriptor set prevents requests from an abandoned future from
    /// leaking into the new branch.
    pub fn snapshot_terrain_requests(&self) -> Vec<crate::terrain::TerrainSource> {
        self.terrain_requests.borrow().iter().cloned().collect()
    }

    /// Replace the logical terrain hydration queue from a whole-shell snapshot.
    pub fn restore_terrain_requests(&self, requests: Vec<crate::terrain::TerrainSource>) {
        *self.terrain_requests.borrow_mut() = requests.into_iter().collect();
    }

    /// Discard only the in-flight preload driver state before restoring a
    /// whole-shell snapshot. Decoded pipeline handles and terrain hydration
    /// remain warm; the snapshot's logical preload commands are re-submitted
    /// on the next frame.
    pub fn reset_preloads(&self) {
        self.preloads.borrow_mut().clear();
    }

    fn drive_terrain_requests(&self, asset_cache: &Arc<AssetCache>) {
        self.terrain_requests.borrow_mut().retain(|source| {
            let handle = asset_cache
                .load_asset_with_pipeline(self.heightmap_pipeline.clone(), &source.locator);
            self.terrain_decode_residency
                .borrow_mut()
                .mark_unsettled(&source.while_pending, |locator| {
                    asset_cache.is_unsettled(locator)
                });
            let resolved = crate::asset::resolve_while_pending_state(
                asset_cache,
                &self.heightmap_pipeline,
                &handle,
                &source.while_pending,
            );
            let primary_is_loading =
                matches!(&resolved, crate::asset::WhilePendingState::Loading(_));
            self.terrain_decode_residency.borrow_mut().mark_source(
                &source.locator,
                &source.while_pending,
                primary_is_loading,
                |locator| asset_cache.is_unsettled(locator),
            );
            match resolved {
                crate::asset::WhilePendingState::Loading(stand_in) => {
                    if let Some(data) = stand_in {
                        crate::terrain::publish_heightmap(source, data);
                    }
                    true
                }
                crate::asset::WhilePendingState::Loaded(data) => {
                    crate::terrain::publish_heightmap(source, data);
                    crate::asset::while_pending_chain_is_unsettled(
                        asset_cache,
                        &source.while_pending,
                    )
                }
                crate::asset::WhilePendingState::Failed => {
                    // Rendering uses the pipeline fallback after terminal
                    // failure; publish that same flat surface for collision.
                    let data = handle.fallback();
                    crate::terrain::publish_heightmap(source, data);
                    crate::asset::while_pending_chain_is_unsettled(
                        asset_cache,
                        &source.while_pending,
                    )
                }
            }
        });
    }

    fn draw_terrain(
        &self,
        render_context: &RenderContext,
        terrain: &crate::terrain::TerrainDescription,
        world: &Matrix4<f32>,
        projection: &Matrix4<f32>,
        view: &Matrix4<f32>,
    ) {
        let handle = render_context
            .asset_cache
            .load_asset_with_pipeline(self.heightmap_pipeline.clone(), &terrain.heightmap);
        // Snapshot residency before polling. A hot-reloaded stand-in can
        // decode and settle synchronously inside resolve_while_pending_state;
        // after that poll is_unsettled() is already false, so a post-poll
        // mark alone would let the new decoded handle escape eviction.
        self.terrain_decode_residency
            .borrow_mut()
            .mark_unsettled(&terrain.while_pending, |locator| {
                render_context.asset_cache.is_unsettled(locator)
            });
        let resolved = crate::asset::resolve_while_pending_state(
            &render_context.asset_cache,
            &self.heightmap_pipeline,
            &handle,
            &terrain.while_pending,
        );
        let source_descriptor = terrain.source();
        let primary_is_loading = matches!(&resolved, crate::asset::WhilePendingState::Loading(_));
        self.terrain_decode_residency.borrow_mut().mark_source(
            &terrain.heightmap,
            &terrain.while_pending,
            primary_is_loading,
            |locator| render_context.asset_cache.is_unsettled(locator),
        );
        let source = match resolved {
            crate::asset::WhilePendingState::Loaded(data) => {
                crate::terrain::publish_heightmap(&source_descriptor, data.clone());
                data
            }
            crate::asset::WhilePendingState::Loading(Some(data)) => {
                crate::terrain::publish_heightmap(&source_descriptor, data.clone());
                data
            }
            crate::asset::WhilePendingState::Loading(None) => handle.fallback(),
            crate::asset::WhilePendingState::Failed => {
                let fallback = handle.fallback();
                crate::terrain::publish_heightmap(&source_descriptor, fallback.clone());
                fallback
            }
        };
        // Drawing ordinarily polls again next frame. If the node disappears,
        // retain any source or placeholder already in flight so the shared
        // asset-progress gate cannot be stranded indefinitely.
        if primary_is_loading
            || crate::asset::while_pending_chain_is_unsettled(
                &render_context.asset_cache,
                &terrain.while_pending,
            )
        {
            crate::terrain::request_heightmap(source_descriptor);
        }
        // Colormaps first: while both are ready the lit maps are not needed.
        // Every map is requested each draw, ready or not, so both colormaps
        // load (and stay cached) before a `blend` change first samples one.
        let colormap_bound = terrain.colormap.as_ref().and_then(|colormap| {
            let pipeline = &self.terrain_colormap_pipeline;
            let maps = [&colormap.day, &colormap.night]
                .map(|map| terrain_texture(render_context, pipeline, map));
            let detail = terrain.colormap_detail.as_ref().and_then(|detail| {
                terrain_texture(
                    render_context,
                    &self.terrain_detail_pipeline,
                    &detail.texture,
                )
            });
            // Requested whether or not a flashlight is on, so turning one on
            // uploads nothing.
            let normal_map = terrain.normal_map.as_ref().and_then(|map| {
                terrain_texture(render_context, &self.terrain_normal_map_pipeline, map)
            });
            let materials = terrain.materials.as_ref().and_then(|materials| {
                let splat =
                    terrain_texture(render_context, &self.terrain_splat_pipeline, &materials.splat);
                splat.zip(self.terrain_material_arrays(render_context, materials))
            });
            let [Some(day), Some(night)] = maps else {
                return None;
            };
            day.bind(crate::terrain_renderer::COLORMAP_UNITS[0], render_context);
            night.bind(crate::terrain_renderer::COLORMAP_UNITS[1], render_context);
            let detail_average = detail.map(|detail| {
                detail.bind(crate::terrain_renderer::COLORMAP_UNITS[2], render_context);
                detail.average_color()
            });
            let normal_map = normal_map
                .map(|map| map.bind(crate::terrain_renderer::COLORMAP_UNITS[3], render_context))
                .is_some();
            let materials = materials.map(|(splat, arrays)| {
                let units = crate::terrain_renderer::MATERIAL_UNITS;
                splat.bind(units[0], render_context);
                unsafe {
                    render_context.gl.active_texture(glow::TEXTURE0 + units[1]);
                    render_context
                        .gl
                        .bind_texture(glow::TEXTURE_2D_ARRAY, Some(arrays.albedo));
                }
                arrays
            });
            Some(crate::terrain_renderer::ColormapBound {
                detail_average,
                normal_map,
                materials,
            })
        });
        // Detail maps stream like any other texture. Bind them before the
        // terrain program runs; a map still loading leaves the whole set
        // unbound so the terrain shows its flat band colors rather than a
        // checkerboard smeared across kilometres.
        let detail_bound = terrain
            .detail_textures()
            .filter(|_| colormap_bound.is_none())
            .and_then(|maps| {
                let textures = maps.map(|map| {
                    terrain_texture(render_context, &self.terrain_detail_pipeline, map)
                });
                let mut averages = [[1.0f32; 3]; 4];
                for (index, texture) in textures.iter().enumerate() {
                    let texture = texture.as_ref()?;
                    texture.bind(TERRAIN_DETAIL_UNIT0 + index as u32, render_context);
                    averages[index] = texture.average_color();
                }
                Some(averages)
            });
        self.terrain_renderer.borrow_mut().draw(
            render_context,
            terrain,
            source,
            world,
            projection,
            view,
            detail_bound,
            colormap_bound,
        );
    }

    #[cfg(test)]
    pub(crate) fn preloads_in_flight(&self) -> usize {
        self.preloads.borrow().len()
    }

    /// Create (or recreate, if the declared size changed) the buffers for a
    /// render target. Called for every declared target before any pass runs;
    /// `clear` is the target pass's background (its fog color when fogged).
    pub fn ensure_render_target(
        &self,
        gl: &glow::Context,
        desc: &RenderTargetDescriptor,
        clear: [f32; 3],
    ) {
        let mut targets = self.render_targets.borrow_mut();
        let stale = targets
            .get(&desc.id)
            .is_some_and(|b| (b.width, b.height) != (desc.width.max(1), desc.height.max(1)));
        if stale {
            targets.remove(&desc.id).unwrap().delete(gl);
        }
        targets
            .entry(desc.id.clone())
            .or_insert_with(|| RenderTargetBuffers::new(gl, desc.width, desc.height, clear));
    }

    /// The framebuffer + size a target pass renders into. Handles are `Copy` —
    /// the borrow is released before rendering starts.
    pub fn render_target_write(&self, id: &str) -> Option<(glow::Framebuffer, u32, u32)> {
        self.render_targets
            .borrow()
            .get(id)
            .map(|b| (b.write_fbo(), b.width, b.height))
    }

    /// Publish a finished target pass: readers now sample the new image.
    pub fn finish_render_target_write(&self, gl: &glow::Context, id: &str) {
        if let Some(buffers) = self.render_targets.borrow_mut().get_mut(id) {
            buffers.publish(gl);
        }
    }

    /// Whether target `id`'s pass must render `frame` this call. Not when it
    /// would draw what the target already shows ([`RetainedPass`]). A changed
    /// retained pass renders at most one a frame (both eyes of a stereo pair
    /// share a frame id, so they agree); one put off waits at most
    /// [`RETAINED_MAX_WAIT`] frames. Any other pass renders every call.
    pub fn target_pass_due(&self, id: &str, frame: &Frame, stamp: Option<PassStamp>) -> bool {
        if self.web_page_fills(id) {
            return false;
        }
        let mut targets = self.render_targets.borrow_mut();
        let Some(buffers) = targets.get_mut(id) else {
            return true;
        };
        let Some(retained) = &buffers.retained else {
            return true;
        };
        if retained.matches(frame, stamp) {
            // Back to what it shows (e.g. a change undone): no longer waiting.
            buffers.deferred_since = None;
            return false;
        }
        let now = self.current_frame.get();
        let (budget_frame, rendered) = self.retained_renders.get();
        let rendered = if budget_frame == now { rendered } else { 0 };
        let since = *buffers.deferred_since.get_or_insert(now);
        if rendered == 0 || now.wrapping_sub(since) >= RETAINED_MAX_WAIT {
            self.retained_renders.set((now, rendered + 1));
            true
        } else {
            false
        }
    }

    /// Whether a live web page fills target `id`: no other pass writes it.
    pub fn web_page_fills(&self, id: &str) -> bool {
        self.web_page_targets.borrow().contains(id)
    }

    /// The targets web pages fill this frame. One that stops being filled
    /// draws its own pass again, whatever it last recorded.
    pub fn set_web_page_targets(&self, live: HashSet<String>) {
        let mut targets = self.render_targets.borrow_mut();
        for id in self.web_page_targets.borrow().difference(&live) {
            if let Some(buffers) = targets.get_mut(id) {
                buffers.retained = None;
            }
        }
        *self.web_page_targets.borrow_mut() = live;
    }

    /// Note what target `id` now shows, after its pass rendered `frame`.
    pub fn record_target_pass(&self, id: &str, frame: &Frame, stamp: Option<PassStamp>) {
        if let Some(buffers) = self.render_targets.borrow_mut().get_mut(id) {
            buffers.retained = RetainedPass::of(frame, stamp);
            buffers.deferred_since = None;
        }
    }

    /// The texture materials sample for a target id, if it exists.
    pub fn render_target_read_texture(&self, id: &str) -> Option<glow::Texture> {
        self.render_targets
            .borrow()
            .get(id)
            .map(|b| b.read_texture())
    }

    /// A 1x1 magenta texture bound when a material references a render target
    /// no frame declares — loud on screen, and `warn_once` says why.
    fn lightmap_sampler(&self, gl: &glow::Context) -> glow::Sampler {
        if let Some(sampler) = self.lightmap_sampler.get() {
            return sampler;
        }
        let sampler = unsafe {
            let sampler = gl.create_sampler().expect("lightmap sampler");
            for (param, value) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.sampler_parameter_i32(sampler, param, value as i32);
            }
            sampler
        };
        self.lightmap_sampler.set(Some(sampler));
        sampler
    }

    pub fn fallback_texture(&self, gl: &glow::Context) -> glow::Texture {
        let mut fallback = self.fallback_texture.borrow_mut();
        *fallback.get_or_insert_with(|| unsafe {
            let texture = gl.create_texture().expect("fallback texture");
            crate::gpu_counters::gpu_counters().texture_created();
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                // A color texture: sRGB storage, decoded by the hardware like
                // every other albedo (255-magenta survives exactly).
                glow::SRGB8_ALPHA8 as i32,
                1,
                1,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&[255, 0, 255, 255])),
            );
            crate::gpu_counters::gpu_counters().uploaded(4);
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MIN_FILTER,
                glow::NEAREST as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MAG_FILTER,
                glow::NEAREST as i32,
            );
            gl.bind_texture(glow::TEXTURE_2D, None);
            texture
        })
    }

    /// A texture compiled into the runtime, uploaded on first use and cached
    /// for the process lifetime. No asset cache, no IO, no fetch — so it is
    /// ready on the very first frame that draws it, on every target.
    ///
    /// Filtering is deliberately NOT set here: `bind_texture_description`
    /// reasserts wrap and filter on every bind (builtin textures share one GL
    /// object across draws, exactly like file textures), so a `Sprite.nearest`
    /// subtree and a `Sprite.linear` one can sample the same atlas in one
    /// frame.
    pub fn builtin_texture(&self, gl: &glow::Context, which: BuiltinTexture) -> glow::Texture {
        let mut textures = self.builtin_textures.borrow_mut();
        *textures.entry(which).or_insert_with(|| {
            let data = match which {
                BuiltinTexture::FontAtlas => crate::sprite_font::atlas_texture_data(),
            };
            unsafe {
                let texture = gl.create_texture().expect("builtin texture");
                crate::gpu_counters::gpu_counters().texture_created();
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    // Sprite-font glyphs are color: sRGB storage (the atlas is
                    // pure white/transparent, which sRGB maps exactly).
                    glow::SRGB8_ALPHA8 as i32,
                    data.width as i32,
                    data.height as i32,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(Some(&data.bytes)),
                );
                crate::gpu_counters::gpu_counters().uploaded(data.bytes.len());
                gl.bind_texture(glow::TEXTURE_2D, None);
                texture
            }
        })
    }

    /// Log `message` the first time `key` is seen (per-key, once per run) —
    /// render-loop warnings must not spam every frame.
    /// Like [`SceneContext::warn_once`], but the message is built only on the
    /// first sighting — for render-loop call sites where formatting the
    /// message every frame would itself be a per-frame cost.
    pub fn warn_once_with(&self, key: &str, message: impl FnOnce() -> String) {
        if self
            .render_target_warned
            .borrow_mut()
            .insert(key.to_string())
        {
            warn_line(&message());
        }
    }

    pub fn warn_once(&self, key: &str, message: &str) {
        if self
            .render_target_warned
            .borrow_mut()
            .insert(key.to_string())
        {
            warn_line(message);
        }
    }

    /// `materials`' layer arrays, once every map has loaded; `None` while
    /// loading or after a failure (warned once, never retried).
    fn terrain_material_arrays(
        &self,
        render_context: &RenderContext,
        materials: &crate::terrain::TerrainMaterials,
    ) -> Option<crate::terrain_renderer::MaterialsBound> {
        let maps = terrain_materials::locators(materials);
        let key = maps.join("\n");
        let mut cache = self.terrain_materials.borrow_mut();
        let entry = cache.entry(key.clone()).or_insert_with(|| {
            terrain_materials::MaterialsEntry::Loading(
                maps.iter()
                    .map(|map| {
                        render_context
                            .asset_cache
                            .load_asset_with_pipeline(self.raw_image_pipeline.clone(), map)
                    })
                    .collect(),
            )
        });
        let handles = match entry {
            terrain_materials::MaterialsEntry::Ready(bound) => return Some(*bound),
            terrain_materials::MaterialsEntry::Failed => return None,
            terrain_materials::MaterialsEntry::Loading(handles) => handles,
        };
        match terrain_materials::poll(render_context.gl, materials, handles) {
            Ok(None) => None,
            Ok(Some(bound)) => {
                // The arrays hold the texels now; drop the decoded copies.
                for map in &maps {
                    self.raw_image_pipeline.evict(map);
                }
                *entry = terrain_materials::MaterialsEntry::Ready(bound);
                Some(bound)
            }
            Err(why) => {
                *entry = terrain_materials::MaterialsEntry::Failed;
                drop(cache);
                self.warn_once(&key, &format!("[terrain] materials disabled: {why}"));
                None
            }
        }
    }

    /// The cubemap for `desc`, once all six faces have loaded. `None` while
    /// faces are still loading (skip the draw — the clear color shows) or
    /// after a failure (warned once, never retried).
    fn skybox_texture(
        &self,
        gl: &glow::Context,
        asset_cache: &Arc<AssetCache>,
        desc: &SkyboxDescription,
    ) -> Option<glow::Texture> {
        let key = desc.faces().join("\n");
        let mut skyboxes = self.skyboxes.borrow_mut();
        let entry = skyboxes.entry(key.clone()).or_insert_with(|| {
            SkyboxEntry::Loading(
                desc.faces()
                    .iter()
                    .map(|path| {
                        asset_cache.load_asset_with_pipeline(self.raw_image_pipeline.clone(), path)
                    })
                    .collect(),
            )
        });

        match entry {
            SkyboxEntry::Ready(texture) => Some(*texture),
            SkyboxEntry::Failed => None,
            SkyboxEntry::Loading(handles) => {
                // Poll EVERY handle each call: futures only advance when
                // polled (noop waker), and a wasm fetch doesn't even start
                // until its first poll — an early return on the first
                // pending face would serialize the six downloads.
                let mut faces: Vec<Arc<TextureData>> = Vec::with_capacity(6);
                let mut pending = false;
                let mut failed: Option<&str> = None;
                for (handle, path) in handles.iter().zip(desc.faces()) {
                    match handle.poll_state() {
                        AssetPollState::Loaded(data) => faces.push(data),
                        AssetPollState::Loading => pending = true,
                        AssetPollState::Failed => failed = Some(path),
                    }
                }
                if let Some(path) = failed {
                    let message = format!(
                        "[skybox] face \"{path}\" failed to load — skybox \
disabled for this set"
                    );
                    *entry = SkyboxEntry::Failed;
                    drop(skyboxes);
                    self.warn_once(&key, &message);
                    return None;
                }
                if pending {
                    return None;
                }
                // All six decoded: validate (square, uniform, non-empty —
                // a 0x0 face is the raw pipeline's undecodable sentinel).
                let (w, h) = (faces[0].width, faces[0].height);
                let valid = w > 0 && w == h && faces.iter().all(|f| f.width == w && f.height == h);
                if !valid {
                    *entry = SkyboxEntry::Failed;
                    drop(skyboxes);
                    self.warn_once(
                        &key,
                        "[skybox] faces must all be square and the same size — \
skybox disabled for this set",
                    );
                    return None;
                }
                let texture = unsafe {
                    let texture = gl.create_texture().expect("skybox cubemap");
                    crate::gpu_counters::gpu_counters().texture_created();
                    gl.bind_texture(glow::TEXTURE_CUBE_MAP, Some(texture));
                    for (i, face) in faces.iter().enumerate() {
                        gl.tex_image_2d(
                            glow::TEXTURE_CUBE_MAP_POSITIVE_X + i as u32,
                            0,
                            // Sky faces are color images: sRGB storage.
                            glow::SRGB8_ALPHA8 as i32,
                            w as i32,
                            h as i32,
                            0,
                            glow::RGBA,
                            glow::UNSIGNED_BYTE,
                            glow::PixelUnpackData::Slice(Some(&face.bytes)),
                        );
                        crate::gpu_counters::gpu_counters().uploaded(face.bytes.len());
                    }
                    gl.tex_parameter_i32(
                        glow::TEXTURE_CUBE_MAP,
                        glow::TEXTURE_MIN_FILTER,
                        glow::LINEAR as i32,
                    );
                    gl.tex_parameter_i32(
                        glow::TEXTURE_CUBE_MAP,
                        glow::TEXTURE_MAG_FILTER,
                        glow::LINEAR as i32,
                    );
                    // Single declared mip level: unambiguously complete (the
                    // ShadowMap/render-target macOS recipe).
                    gl.tex_parameter_i32(glow::TEXTURE_CUBE_MAP, glow::TEXTURE_BASE_LEVEL, 0);
                    gl.tex_parameter_i32(glow::TEXTURE_CUBE_MAP, glow::TEXTURE_MAX_LEVEL, 0);
                    gl.tex_parameter_i32(
                        glow::TEXTURE_CUBE_MAP,
                        glow::TEXTURE_WRAP_S,
                        glow::CLAMP_TO_EDGE as i32,
                    );
                    gl.tex_parameter_i32(
                        glow::TEXTURE_CUBE_MAP,
                        glow::TEXTURE_WRAP_T,
                        glow::CLAMP_TO_EDGE as i32,
                    );
                    gl.tex_parameter_i32(
                        glow::TEXTURE_CUBE_MAP,
                        glow::TEXTURE_WRAP_R,
                        glow::CLAMP_TO_EDGE as i32,
                    );
                    gl.bind_texture(glow::TEXTURE_CUBE_MAP, None);
                    texture
                };
                *entry = SkyboxEntry::Ready(texture);
                Some(texture)
            }
        }
    }

    /// Draw (and clear) the text leaves this pass queued, in one batch.
    pub fn draw_texts(
        &self,
        render_context: &RenderContext,
        projection_matrix: &Matrix4<f32>,
        view_matrix: &Matrix4<f32>,
    ) {
        let mut texts = self.texts.borrow_mut();
        if texts.is_empty() {
            return;
        }
        let mut renderer = self.text_renderer.borrow_mut();
        renderer
            .get_or_insert_with(|| text_renderer::TextRenderer::new(render_context.gl))
            .draw(render_context, &mut texts, projection_matrix, view_matrix);
        texts.clear();
    }

    /// Forget queued text leaves without drawing them, and reset the walk's
    /// text state: a pass's start, or a view that draws no text.
    pub fn discard_texts(&self) {
        self.texts.borrow_mut().clear();
        self.text_state.set(TextState::ROOT);
    }

    /// The text leaves queued so far, to put back with `queue_texts` once a
    /// pass within this one has drawn.
    pub(crate) fn take_texts(&self) -> Vec<TextDraw> {
        self.texts.take()
    }

    pub(crate) fn queue_texts(&self, texts: Vec<TextDraw>) {
        self.texts.replace(texts);
    }

    /// Set what text leaves take from above, returning the previous state.
    pub(crate) fn replace_text_state(&self, state: TextState) -> TextState {
        self.text_state.replace(state)
    }

    /// Draw `desc`'s skybox: right after the pass's clear, before
    /// `Scene3D::render`. The unit cube is drawn from the inside (this
    /// engine never enables face culling), glued to the camera by a
    /// translation-stripped view, at NDC depth 1.0 (`gl_Position.xyww`) —
    /// LEQUAL lets it pass against the cleared depth, and `depth_mask(false)`
    /// keeps it from occluding anything. Skipped (clear color shows) while
    /// faces load or after a face failure.
    pub fn draw_skybox(
        &self,
        render_context: &RenderContext,
        desc: &SkyboxDescription,
        projection_matrix: &Matrix4<f32>,
        view_matrix: &Matrix4<f32>,
    ) {
        let gl = render_context.gl;
        let Some(texture) = self.skybox_texture(gl, &render_context.asset_cache, desc) else {
            return;
        };

        let mut program = self.skybox_program.borrow_mut();
        let (shader, uniforms) = program.get_or_insert_with(render_context, || {
            let vertex = Shader::build(
                gl,
                ShaderType::Vertex,
                SKYBOX_VERTEX_SHADER_SOURCE,
                render_context.shader_version,
            );
            let fragment = Shader::build(
                gl,
                ShaderType::Fragment,
                SKYBOX_FRAGMENT_SHADER_SOURCE,
                render_context.shader_version,
            );
            let shader = ShaderProgram::link(gl, &vertex, &fragment);
            let uniforms = SkyboxUniforms {
                view_projection_loc: shader.get_uniform_location(gl, "viewProjection"),
                skybox_loc: shader.get_uniform_location(gl, "skybox"),
                output: crate::color_space::OutputEncodeUniform::get(&shader, gl),
            };
            (shader, uniforms)
        });

        let eyes = about_each_eye(projection_matrix, view_matrix, self.other_eye());
        unsafe {
            shader.use_program(gl);
            shader.set_uniform_matrix4s(gl, &uniforms.view_projection_loc, eyes);
            shader.set_uniform_1i(gl, &uniforms.skybox_loc, 0);
            uniforms
                .output
                .set(
                    shader,
                    gl,
                    render_context.output_srgb_encode,
                    render_context.output_alpha(),
                );
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_CUBE_MAP, Some(texture));

            gl.depth_func(glow::LEQUAL);
            gl.depth_mask(false);
        }
        self.cube.borrow_mut().draw(gl);
        unsafe {
            gl.depth_mask(true);
            gl.depth_func(glow::LESS);
            gl.bind_texture(glow::TEXTURE_CUBE_MAP, None);
        }
    }

    /// Draw `Frame.withSkyGradient`'s sky as a fullscreen triangle at the far
    /// depth, so only pixels the scene left uncovered shade it. Colors are
    /// authored sRGB; they decode here like the fog's.
    pub fn draw_sky_gradient(
        &self,
        render_context: &RenderContext,
        horizon: [f32; 3],
        zenith: [f32; 3],
        projection_matrix: &Matrix4<f32>,
        view_matrix: &Matrix4<f32>,
    ) {
        let gl = render_context.gl;
        let mut program = self.sky_gradient_program.borrow_mut();
        let (shader, uniforms) = program.get_or_insert_with(render_context, || {
            let vertex = Shader::build(
                gl,
                ShaderType::Vertex,
                SKY_GRADIENT_VERTEX_SHADER_SOURCE,
                render_context.shader_version,
            );
            let fragment = Shader::build(
                gl,
                ShaderType::Fragment,
                &format!("{}\n{}", crate::fog::FOG_GLSL, SKY_GRADIENT_FRAGMENT_SHADER_SOURCE),
                render_context.shader_version,
            );
            let shader = ShaderProgram::link(gl, &vertex, &fragment);
            let uniforms = SkyGradientUniforms {
                vao: unsafe { gl.create_vertex_array() }.expect("sky gradient: create vao"),
                inverse_view_projection_loc: shader
                    .get_uniform_location(gl, "inverseViewProjection"),
                horizon_loc: shader.get_uniform_location(gl, "skyHorizon"),
                zenith_loc: shader.get_uniform_location(gl, "skyZenith"),
                output: crate::color_space::OutputEncodeUniform::get(&shader, gl),
            };
            (shader, uniforms)
        });

        // Unprojected points are relative to each eye.
        let [left, right] = about_each_eye(projection_matrix, view_matrix, self.other_eye());
        let (Some(left), Some(right)) = (left.invert(), right.invert()) else {
            return;
        };
        let [hr, hg, hb] = crate::color_space::srgb_to_linear3(horizon);
        let [zr, zg, zb] = crate::color_space::srgb_to_linear3(zenith);
        unsafe {
            shader.use_program(gl);
            shader.set_uniform_matrix4s(gl, &uniforms.inverse_view_projection_loc, [left, right]);
            shader.set_uniform_vec3(gl, &uniforms.horizon_loc, &cgmath::vec3(hr, hg, hb));
            shader.set_uniform_vec3(gl, &uniforms.zenith_loc, &cgmath::vec3(zr, zg, zb));
            uniforms.output.set(
                shader,
                gl,
                render_context.output_srgb_encode,
                render_context.output_alpha(),
            );
            gl.depth_func(glow::LEQUAL);
            gl.depth_mask(false);
            gl.bind_vertex_array(Some(uniforms.vao));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            gl.bind_vertex_array(None);
            gl.depth_mask(true);
            gl.depth_func(glow::LESS);
        }
    }

    pub(crate) fn portal_mask(
        &self,
        gl: &glow::Context,
        shader_version: &str,
    ) -> &crate::portal::PortalMask {
        self.portal_mask
            .get_or_init(|| crate::portal::PortalMask::new(gl, shader_version))
    }

    /// Draw the stand-in room behind a passthrough frame that has no real feed
    /// (`crate::passthrough_room`): behind everything, like the skybox, from
    /// `eye` (the floor grid is world-anchored).
    pub fn draw_passthrough_room(
        &self,
        render_context: &RenderContext,
        projection_matrix: &Matrix4<f32>,
        view_matrix: &Matrix4<f32>,
        eye: [f32; 3],
    ) {
        use crate::passthrough_room::{ROOM_FRAGMENT_SHADER_SOURCE, ROOM_VERTEX_SHADER_SOURCE};
        let gl = render_context.gl;
        let mut program = self.passthrough_room_program.borrow_mut();
        let (shader, uniforms) = program.get_or_insert_with(|| {
            let vertex = Shader::build(
                gl,
                ShaderType::Vertex,
                ROOM_VERTEX_SHADER_SOURCE,
                render_context.shader_version,
            );
            let fragment = Shader::build(
                gl,
                ShaderType::Fragment,
                ROOM_FRAGMENT_SHADER_SOURCE,
                render_context.shader_version,
            );
            let shader = ShaderProgram::link(gl, &vertex, &fragment);
            let uniforms = RoomUniforms {
                view_projection_loc: shader.get_uniform_location(gl, "viewProjection"),
                eye_loc: shader.get_uniform_location(gl, "eye"),
                output: crate::color_space::OutputEncodeUniform::get(&shader, gl),
            };
            (shader, uniforms)
        });

        let eyes = about_each_eye(projection_matrix, view_matrix, None);
        unsafe {
            shader.use_program(gl);
            shader.set_uniform_matrix4s(gl, &uniforms.view_projection_loc, eyes);
            shader.set_uniform_vec3(gl, &uniforms.eye_loc, &cgmath::Vector3::from(eye));
            uniforms
                .output
                .set(
                    shader,
                    gl,
                    render_context.output_srgb_encode,
                    render_context.output_alpha(),
                );
            gl.depth_func(glow::LEQUAL);
            gl.depth_mask(false);
        }
        self.cube.borrow_mut().draw(gl);
        unsafe {
            gl.depth_mask(true);
            gl.depth_func(glow::LESS);
        }
    }

    /// Draw `grid` onto the surfaces in `depth` (`crate::surface_grid`): a
    /// fullscreen pass blended over what is already drawn, with no depth test
    /// or write. `eye_view_projection` and `eye` are this pass's camera.
    pub fn draw_surface_grid(
        &self,
        render_context: &RenderContext,
        grid: &crate::surface_grid::SurfaceGrid,
        depth: crate::environment_depth::EnvironmentDepthView,
        eye_view_projection: &Matrix4<f32>,
        eye: [f32; 3],
    ) {
        use crate::surface_grid::{
            DEPTH_WALK_GLSL, GRID_FRAGMENT_SHADER_SOURCE, GRID_LINES_GLSL,
            GRID_VERTEX_SHADER_SOURCE,
        };
        let gl = render_context.gl;
        let mut program = self.surface_grid_program.borrow_mut();
        let (shader, uniforms) = program.get_or_insert_with(|| {
            let vertex = Shader::build(
                gl,
                ShaderType::Vertex,
                GRID_VERTEX_SHADER_SOURCE,
                render_context.shader_version,
            );
            let fragment = Shader::build(
                gl,
                ShaderType::Fragment,
                &format!("{GRID_LINES_GLSL}\n{DEPTH_WALK_GLSL}\n{GRID_FRAGMENT_SHADER_SOURCE}"),
                render_context.shader_version,
            );
            let shader = ShaderProgram::link(gl, &vertex, &fragment);
            let uniforms = GridUniforms {
                walk: DepthWalkUniforms::get(&shader, gl),
                cell_loc: shader.get_uniform_location(gl, "cell"),
                color_loc: shader.get_uniform_location(gl, "color"),
                output: crate::color_space::OutputEncodeUniform::get(&shader, gl),
            };
            (shader, uniforms)
        });
        unsafe {
            shader.use_program(gl);
            // A degenerate camera or depth view has no inverse: draw nothing.
            if uniforms.walk.set(shader, gl, &depth, eye_view_projection, eye).is_none() {
                return;
            }
            shader.set_uniform_1f(gl, &uniforms.cell_loc, grid.cell);
            let [r, g, b] = grid.color;
            shader.set_uniform_vec3(gl, &uniforms.color_loc, &cgmath::vec3(r, g, b));
            // Straight alpha, source-over: over a composited feed's
            // transparent clear the eye buffer keeps the line's alpha.
            uniforms.output.set(
                shader,
                gl,
                render_context.output_srgb_encode,
                crate::color_space::OutputAlpha::Blend,
            );
            gl.enable(glow::BLEND);
            gl.blend_func_separate(
                glow::SRC_ALPHA,
                glow::ONE_MINUS_SRC_ALPHA,
                glow::ONE,
                glow::ONE_MINUS_SRC_ALPHA,
            );
            gl.disable(glow::DEPTH_TEST);
            gl.depth_mask(false);
        }
        self.quad.borrow_mut().draw(gl);
        unsafe {
            gl.depth_mask(true);
            gl.enable(glow::DEPTH_TEST);
            gl.disable(glow::BLEND);
            gl.bind_texture(glow::TEXTURE_2D_ARRAY, None);
        }
    }

    /// Write the depth of the surfaces in `depth` (`crate::room_occlusion`):
    /// a fullscreen depth-only pass, so the scene drawn after it is hidden
    /// behind them. `eye_view_projection` and `eye` are this pass's camera.
    pub fn draw_room_occlusion(
        &self,
        render_context: &RenderContext,
        depth: crate::environment_depth::EnvironmentDepthView,
        eye_view_projection: &Matrix4<f32>,
        eye: [f32; 3],
    ) {
        use crate::room_occlusion::{
            OCCLUSION_FRAGMENT_SHADER_SOURCE, OCCLUSION_VERTEX_SHADER_SOURCE,
        };
        use crate::surface_grid::DEPTH_WALK_GLSL;
        let gl = render_context.gl;
        let mut program = self.room_occlusion_program.borrow_mut();
        let (shader, uniforms) = program.get_or_insert_with(|| {
            let vertex = Shader::build(
                gl,
                ShaderType::Vertex,
                OCCLUSION_VERTEX_SHADER_SOURCE,
                render_context.shader_version,
            );
            let fragment = Shader::build(
                gl,
                ShaderType::Fragment,
                &format!("{DEPTH_WALK_GLSL}\n{OCCLUSION_FRAGMENT_SHADER_SOURCE}"),
                render_context.shader_version,
            );
            let shader = ShaderProgram::link(gl, &vertex, &fragment);
            let uniforms = OcclusionUniforms {
                walk: DepthWalkUniforms::get(&shader, gl),
                eye_view_projection_loc: shader.get_uniform_location(gl, "eyeViewProjection"),
            };
            (shader, uniforms)
        });
        unsafe {
            shader.use_program(gl);
            if uniforms.walk.set(shader, gl, &depth, eye_view_projection, eye).is_none() {
                return;
            }
            shader.set_uniform_matrix4(gl, &uniforms.eye_view_projection_loc, eye_view_projection);
            // Depth writes need the test on. LESS against the fresh clear
            // (1.0) keeps one depth direction for the GPU's early culling.
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LESS);
            gl.depth_mask(true);
            gl.color_mask(false, false, false, false);
        }
        self.quad.borrow_mut().draw(gl);
        unsafe {
            gl.color_mask(true, true, true, true);
            gl.bind_texture(glow::TEXTURE_2D_ARRAY, None);
        }
    }

    /// Composite `textures` onto the currently-bound framebuffer as a weighted
    /// average — the screen-space compositor pass (docs/time-travel.md T5). Each
    /// texture is a full offscreen render of one `Frame`; `weights[i]` scales
    /// input `i` (caller normalizes to sum 1 for an average). Draws a fullscreen
    /// quad with depth-testing off, over whatever the caller cleared, so it can
    /// land in the default framebuffer before the UI overlay (and thus in
    /// `--capture-frame` PNGs). Up to `MAX_COMPOSITE` inputs; extras are dropped
    /// by the caller. The averaging is exact and in-shader — no GL blend state.
    pub fn draw_composite(
        &self,
        gl: &glow::Context,
        shader_version: &str,
        textures: &[glow::Texture],
        weights: &[f32],
        // Renderer-derived: whether the caller framebuffer needs the
        // epilogue's encode (see `crate::color_space`).
        output_srgb_encode: bool,
    ) {
        if textures.is_empty() {
            return;
        }

        {
            let mut program = self.composite_program.borrow_mut();
            if program.is_none() {
                let vertex = Shader::build(
                    gl,
                    ShaderType::Vertex,
                    COMPOSITE_VERTEX_SHADER_SOURCE,
                    shader_version,
                );
                let fragment = Shader::build(
                    gl,
                    ShaderType::Fragment,
                    COMPOSITE_FRAGMENT_SHADER_SOURCE,
                    shader_version,
                );
                let shader = ShaderProgram::link(gl, &vertex, &fragment);
                let uniforms = CompositeUniforms {
                    tex_loc: shader.get_uniform_location(gl, "uTex"),
                    weight_loc: shader.get_uniform_location(gl, "uWeight"),
                    output: crate::color_space::OutputEncodeUniform::get(&shader, gl),
                };
                *program = Some((shader, uniforms));
            }
        }

        // Build the full fixed-size uniform arrays: real inputs for the first
        // `k`, zero-weight padding for the rest (the shader unrolls to
        // MAX_COMPOSITE). Every sampler unit is bound to a valid texture — the
        // padding units reuse input 0, harmless since their weight is 0.
        let k = textures.len().min(weights.len()).min(MAX_COMPOSITE);
        let units: [i32; MAX_COMPOSITE] = std::array::from_fn(|i| i as i32);
        let mut weight_array = [0.0f32; MAX_COMPOSITE];
        weight_array[..k].copy_from_slice(&weights[..k]);

        let program = self.composite_program.borrow();
        let (shader, uniforms) = program
            .as_ref()
            .expect("composite program just initialized");
        unsafe {
            shader.use_program(gl);
            shader.set_uniform_1iv(gl, &uniforms.tex_loc, &units);
            shader.set_uniform_1fv(gl, &uniforms.weight_loc, &weight_array);
            // The composite draws into the caller framebuffer: its inputs are
            // sRGB textures (hardware-decoded to linear).
            uniforms.output.set(
                shader,
                gl,
                output_srgb_encode,
                crate::color_space::OutputAlpha::Opaque,
            );
            for (i, unit) in units.iter().enumerate() {
                gl.active_texture(glow::TEXTURE0 + *unit as u32);
                let texture = if i < k { textures[i] } else { textures[0] };
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            }
            // Fullscreen pass: no depth read/write wanted.
            gl.disable(glow::DEPTH_TEST);
        }
        self.quad.borrow_mut().draw(gl);
        unsafe {
            gl.enable(glow::DEPTH_TEST);
            // Leave the units clean so later passes don't see stale bindings.
            for unit in units.iter() {
                gl.active_texture(glow::TEXTURE0 + *unit as u32);
                gl.bind_texture(glow::TEXTURE_2D, None);
            }
            gl.active_texture(glow::TEXTURE0);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    Cube,
    Sphere,
    Cylinder,
    Quad,
    /// A camera-facing unit quad (spherical billboarding) — the same mesh as
    /// [`Shape::Quad`], but at draw time its local XY axes are mapped to the
    /// ACTIVE PASS's camera right/up, so it always faces the viewer. A local
    /// Z rotation (`Scene.rotateZ` / `Instance.rotateZ`) therefore spins it
    /// in the screen plane, and scale applies as screen-plane width/height.
    ///
    /// The shape itself is camera-free plain data — the view-dependence
    /// exists only at draw time (in both the CPU and hardware-instanced
    /// paths), so stamping semantics, `Scene.equals`, and replay stay honest.
    /// Billboards cast NO shadow: a light-facing depth quad would make the
    /// camera-facing forward quad straddle its own shadow plane and
    /// self-shadow, so both draw paths skip billboards in the depth pass.
    Billboard,
    Plane,
    /// A subdivided XZ grid displaced by per-vertex heights (row-major,
    /// length `rows * cols`).
    Heightmap {
        rows: u32,
        cols: u32,
        heights: Vec<f32>,
    },
    /// A filled CONVEX polygon in the XY plane (z = 0), facing +Z: the points in
    /// order, used verbatim (not re-centered) and triangulated as a fan. The 2D
    /// fill behind `Sprite.polygon` and `Sprite.circle`.
    ///
    /// Convexity is a precondition established at construction — `Sprite.polygon`
    /// rejects a non-convex outline rather than let a fan fill it wrongly — so
    /// rendering does no validation.
    ConvexPolygon {
        points: Vec<[f32; 2]>,
    },
    /// An arbitrary closed triangle mesh — the scene side of a printable
    /// `Solid` (`Solid.toScene`). Shared behind an `Arc` so a scene rebuilt
    /// every frame neither copies the triangles nor re-uploads them: the
    /// renderer keeps one GPU mesh per live `Arc`.
    Mesh { mesh: Arc<MeshData> },
    /// `Scene.text`: `text` set in the MSDF atlas by `layout` (Inter, or the
    /// monospace face as a grid of cells), one line box tall per line, in the XY plane reading from +Z — or, under
    /// a [`SceneObject::Facing`], turned to the pass's camera. Drawn after
    /// the opaque scene in one blended batch; it casts no shadow.
    Text {
        text: String,
        layout: text_layout::TextLayout,
    },
}

impl Shape {
    /// What perf notes and `GET /scene/summary` call it.
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Shape::Cube => "cube",
            Shape::Sphere => "sphere",
            Shape::Cylinder => "cylinder",
            Shape::Quad => "quad",
            Shape::Billboard => "billboard",
            Shape::Plane => "plane",
            Shape::Heightmap { .. } => "heightmap",
            Shape::ConvexPolygon { .. } => "polygon",
            Shape::Mesh { .. } => "mesh",
            Shape::Text { .. } => "text",
        }
    }
}

// The unit primitives' local bounds (see `geometry`). The cylinder fits
// the cube's box.
pub(crate) const CUBE_BOUNDS: Aabb = Aabb::new([-0.5; 3], [0.5; 3]);
const SPHERE_BOUNDS: Aabb = Aabb::new([-1.0; 3], [1.0; 3]);
pub(crate) const QUAD_BOUNDS: Aabb = Aabb::new([-0.5, -0.5, 0.0], [0.5, 0.5, 0.0]);
pub(crate) const PLANE_BOUNDS: Aabb = Aabb::new([-0.5, 0.0, -0.5], [0.5, 0.0, 0.5]);

/// An instanced primitive's local bounds; `None` for the billboard, which
/// turns to face each pass's camera.
fn primitive_bounds(primitive: instancing::InstancedPrimitive) -> Option<Aabb> {
    use instancing::InstancedPrimitive as P;
    match primitive {
        P::Cube | P::Cylinder => Some(CUBE_BOUNDS),
        P::Sphere => Some(SPHERE_BOUNDS),
        P::Quad => Some(QUAD_BOUNDS),
        P::Plane => Some(PLANE_BOUNDS),
        P::Billboard => None,
    }
}

/// A `Shape::Mesh`'s GPU buffers. `source` pins the `Arc`, so its address
/// (the cache key) cannot be reused while the entry lives.
struct RetainedMesh {
    _source: Arc<MeshData>,
    gpu: geometry::TriangleMesh,
    bounds: Aabb,
    used: Used,
}

/// A data model's upload (GPU buffers hydrate on first draw and are deleted
/// on eviction).
struct RetainedModel {
    gpu: DataModelGpu,
    used: Used,
}

/// A data model's upload: a drawable rig, or a static model's one mesh and
/// its model-space bounds.
#[derive(Clone)]
enum DataModelGpu {
    Skinned(Arc<Model>),
    Static(Arc<crate::model::StaticMesh>, Aabb),
}

struct RetainedTexture {
    texture: glow::Texture,
    used: Used,
    // A layered atlas's composition on the GPU (one level per layer; all 0
    // is the base), and the frame it last changed.
    levels: Vec<f32>,
    composed_frame: u64,
    // Whether it holds a mip chain (an `Srgb` texture drawn with mips).
    mipmapped: bool,
}

/// Triangle-mesh geometry: positions plus counter-clockwise (outward-facing)
/// index triples.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeshData {
    pub positions: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SceneObject {
    Geometry(Shape),
    Model(ModelDescription),
    Terrain(Box<crate::terrain::TerrainDescription>),
    Material(MaterialDescription, Vec<Scene3D>),
    Group(Vec<Scene3D>),
    /// A TRANSLUCENT subtree — `Scene.opacity`. The `f32` is the subtree's
    /// alpha in `0..=1`; nested `Opacity` nodes multiply.
    ///
    /// The node is only ever built for alpha `< 1`: `Scene.opacity(1.0, s)` is
    /// the identity and returns `s` unchanged. So the presence of this variant
    /// in a scene always means "draw me in the transparent pass", and a scene
    /// that never calls `Scene.opacity` is bit-for-bit the scene it was before
    /// the variant existed.
    Opacity(f32, Vec<Scene3D>),
    /// `Scene.instanced` — one template subtree stamped once per instance.
    ///
    /// Semantically equivalent to the group [`expand_instanced`] builds (a
    /// transformed, tinted copy of `template` per [`InstanceData`]); the
    /// renderer hardware-instances recognized template shapes and CPU-expands
    /// the rest with a once-per-topology perf note. The prelude rejects a
    /// template containing `Scene.opacity` (wrap the instanced node instead),
    /// so this variant never participates in the deferred transparent pass.
    Instanced {
        template: Box<Scene3D>,
        instances: InstanceList,
        /// `Scene.instancedPaint`'s per-copy paints, one per instance; a
        /// stream apart from `instances` so either can change alone.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        paints: Option<PaintList>,
    },
    /// `Scene.cells` / `Scene.inCells` — portal culling; see [`CellsNode`].
    /// Otherwise a group.
    Cells(CellsNode, Vec<Scene3D>),
    /// `Scene.castShadows` — whether the subtree draws into the shadow map.
    /// Otherwise a group: it still renders and receives shadows. The nearest
    /// enclosing node wins, so `true` re-enables casting inside a `false`.
    CastShadows(bool, Vec<Scene3D>),
    /// `Scene.daylight` — how much of the frame's ambient and directional
    /// light reaches the subtree. Otherwise a group. The nearest enclosing
    /// node wins.
    Daylight(f32, Vec<Scene3D>),
    /// `Scene.keepResident` — the subtree draws in no pass, but its GPU
    /// resources (data models and their pixel textures, meshes, instance
    /// buffers) stay resident while the node is in the frame. A `Model.static`
    /// uploads on first sight; the rest once drawn.
    Resident(Vec<Scene3D>),
    /// `Scene.facing` — every text leaf in the subtree turns to each pass's
    /// camera. Otherwise a group.
    Facing(Vec<Scene3D>),
    /// A `Scene.memo` or `Scene.group` result, held by reference so a node
    /// wrapping it (a group, a transform) copies a pointer, not the subtree. Transparent:
    /// it compares, serializes and draws as the object it holds.
    #[serde(untagged, skip_deserializing, serialize_with = "serialize_resolved")]
    Shared(Arc<SceneObject>),
}

/// A [`SceneObject::Cells`] node's role.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum CellsNode {
    /// `Scene.cells`: the subtree's `In` nodes draw only when one of their
    /// cells is visible through portals from the eye (this node's space).
    Walk(Arc<crate::cells::Cells>),
    /// `Scene.inCells`: the subtree is in these cells.
    In(Vec<u32>),
}

impl SceneObject {
    /// The object a `Shared` stands for; any other object is itself. Walkers
    /// match on this, so their `Shared` arm is unreachable.
    pub fn resolved(&self) -> &SceneObject {
        match self {
            SceneObject::Shared(inner) => inner.resolved(),
            other => other,
        }
    }

    /// Owned [`Self::resolved`], for rewriting walkers: clones the shared
    /// object only if something else still holds it.
    pub fn into_resolved(self) -> SceneObject {
        match self {
            SceneObject::Shared(inner) => Arc::unwrap_or_clone(inner).into_resolved(),
            other => other,
        }
    }
}

/// Structural, and blind to sharing: a memoized subtree equals the same
/// subtree built inline. No pointer shortcut, so a NaN stays unequal to itself.
impl PartialEq for SceneObject {
    fn eq(&self, other: &Self) -> bool {
        use SceneObject::*;
        match (self, other) {
            (Shared(a), b) => **a == *b,
            (a, Shared(b)) => *a == **b,
            (Geometry(a), Geometry(b)) => a == b,
            (Model(a), Model(b)) => a == b,
            (Terrain(a), Terrain(b)) => a == b,
            (Material(m, a), Material(n, b)) => m == n && a == b,
            (Group(a), Group(b)) => a == b,
            (Opacity(x, a), Opacity(y, b)) => x == y && a == b,
            (Cells(n, a), Cells(m, b)) => n == m && a == b,
            (CastShadows(x, a), CastShadows(y, b)) => x == y && a == b,
            (Daylight(x, a), Daylight(y, b)) => x == y && a == b,
            (Resident(a), Resident(b)) => a == b,
            (Facing(a), Facing(b)) => a == b,
            (
                Instanced {
                    template: t,
                    instances: i,
                    paints: p,
                },
                Instanced {
                    template: u,
                    instances: j,
                    paints: q,
                },
            ) => t == u && i == j && p == q,
            (Geometry(_), _)
            | (Model(_), _)
            | (Terrain(_), _)
            | (Material(..), _)
            | (Group(_), _)
            | (Opacity(..), _)
            | (Instanced { .. }, _)
            | (Cells(..), _)
            | (CastShadows(..), _)
            | (Daylight(..), _)
            | (Resident(_), _)
            | (Facing(_), _) => false,
        }
    }
}

/// A scene node: what it draws, under a transform.
///
/// `PartialEq` is the structural walk behind `Scene.equals`, and it is
/// deliberately literal about three things:
///
/// - **Floats compare exactly** (transform entries, colors, playheads). Two
///   nodes built by different arithmetic that lands a bit apart are unequal.
/// - **Assets compare by LOCATOR, not by loaded content** — the path/URL
///   string in [`ModelHandle`] / [`TextureDescription`] (and the
///   `while_pending` chain beside it). Nothing here has been loaded, so
///   "equal" means "names the same asset".
/// - **Animation compares as DECLARED** — [`crate::anim::AnimExpr`]'s clip
///   name and playhead seconds, not a sampled pose.
///
/// Children are ordered: a group's list must match element-wise.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scene3D {
    pub obj: SceneObject,
    #[serde(
        serialize_with = "serialize_matrix",
        deserialize_with = "deserialize_matrix"
    )]
    pub xform: Matrix4<f32>,
}

/// A blend-material node the opaque walk reached, queued for its blend pass.
pub(crate) struct BlendDraw<'s> {
    node: &'s Scene3D,
    /// The matrix the walk passed to `node`.
    world: Matrix4<f32>,
    mode: BlendMode,
    /// The enclosing `Scene.cells` walk's visibility, so `Scene.inCells`
    /// below `node` culls as it would have.
    visible: Option<Vec<bool>>,
    /// The enclosing colour and facing, for text below `node`.
    text: TextState,
}

/// The blend draws one opaque walk queued, in scene order.
#[derive(Default)]
pub(crate) struct BlendQueue<'s>(RefCell<Vec<BlendDraw<'s>>>);

impl<'s> BlendQueue<'s> {
    fn push(&self, node: &'s Scene3D, world: &Matrix4<f32>, mode: BlendMode, ctx: &SceneContext) {
        self.0.borrow_mut().push(BlendDraw {
            node,
            world: *world,
            mode,
            visible: ctx.portal_visible.borrow().clone(),
            text: ctx.text_state.get(),
        });
    }

    /// Whether a `mode` node is queued: its blend pass has work.
    pub(crate) fn has(&self, mode: BlendMode) -> bool {
        self.0.borrow().iter().any(|draw| draw.mode == mode)
    }

    /// Draw the queued `stage` nodes, in scene order, under a blend pass's
    /// context (`render_context.blend_stage == Some(stage)`).
    pub(crate) fn draw(
        &self,
        stage: BlendMode,
        render_context: &RenderContext,
        scene_context: &SceneContext,
        projection_matrix: &Matrix4<f32>,
        view_matrix: &Matrix4<f32>,
        root_material: &Box<dyn Material>,
    ) {
        for draw in self.0.borrow_mut().iter_mut().filter(|d| d.mode == stage) {
            let outer = scene_context.portal_visible.replace(draw.visible.take());
            let outer_text = scene_context.text_state.replace(draw.text);
            draw.node.render(
                render_context,
                scene_context,
                &draw.world,
                projection_matrix,
                view_matrix,
                root_material,
            );
            scene_context.text_state.set(outer_text);
            scene_context.portal_visible.replace(outer);
        }
    }
}

/// One unit of the transparent pass: an outermost [`SceneObject::Opacity`]
/// node, ready to be sorted and drawn.
///
/// SORTING GRANULARITY, stated honestly: the transparent pass sorts these
/// whole nodes back-to-front by `centroid`, and nothing finer. There is no
/// per-triangle sort and no depth prepass, so within one translucent subtree
/// overlapping surfaces (including the back faces of a closed mesh — the
/// engine does not cull) blend in traversal order and read denser where they
/// overlap. Two translucent objects that interpenetrate sort by their
/// centroids, which is wrong for the overlapping sliver.
pub struct TransparentDraw<'a> {
    /// The `Opacity` node itself. Rendering it re-applies its own `xform`.
    pub node: &'a Scene3D,
    /// The matrix accumulated ABOVE the node (its parent's world matrix).
    pub parent_world: Matrix4<f32>,
    /// The innermost material enclosing the node, which the deferred draw has
    /// to re-establish — the opaque walk's `current_material` is gone by then.
    pub material: Option<&'a MaterialDescription>,
    /// World-space sort key; see [`Scene3D::leaf_centroid`].
    pub centroid: cgmath::Vector3<f32>,
    /// The colour and facing its text takes from the nodes above it (a
    /// textured material in between keeps an outer `Scene.color`).
    pub(crate) text: TextState,
    /// The nearest enclosing `Scene.daylight` amount, 1 outside any.
    pub(crate) daylight: f32,
}

/// What a text leaf takes from the nodes above it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TextState {
    /// The enclosing material's constant colour (sRGB, as authored).
    pub color: cgmath::Vector4<f32>,
    /// Inside a [`SceneObject::Facing`].
    pub facing: bool,
}

impl TextState {
    /// White, in its own plane.
    pub const ROOT: TextState = TextState {
        color: cgmath::Vector4 { x: 1.0, y: 1.0, z: 1.0, w: 1.0 },
        facing: false,
    };
}

/// Order translucent draws BACK-TO-FRONT for source-over compositing.
///
/// The key is VIEW-SPACE depth, not distance from the eye. Distance is wrong
/// for compositing: a large off-axis foreground node can be farther from the
/// eye than a background node it overlaps on screen, which reverses the blend
/// order exactly where it is visible. View z is also what the depth test
/// agrees with, and using the pass's own view matrix means each stereo eye
/// sorts by its own view.
///
/// The view is right-handed (`look_at_rh`), so the camera looks down `-z` and
/// FARTHER is MORE NEGATIVE — ascending z is back-to-front. `total_cmp` is a
/// genuine total order, so a non-finite centroid (a game built a NaN transform)
/// lands somewhere deterministic instead of making the comparator intransitive,
/// which `sort_by` is allowed to panic on.
///
/// Free of GL, so the ordering is testable headlessly.
/// The billboard model matrix: split the accumulated transform `acc` into its
/// translation `T` and linear part `L` (scale and any authored rotation) and
/// rebuild it as `T * R_view⁻¹ * L`. The inverse view rotation (the transpose
/// of the view's upper 3×3 — every view in the tree comes from `look_at_rh`,
/// so it is orthonormal) maps local X/Y onto the camera's right/up. Keeping
/// the FULL linear part (not just its per-column scale) is what makes
/// `Scene.rotateZ` spin the quad in the screen plane, exactly like the
/// hardware instanced path, which rotates the vertex before mapping it onto
/// the camera axes. Pure — the testable core of billboard placement.
pub(crate) fn billboard_xform(
    acc: &Matrix4<f32>,
    view_matrix: &Matrix4<f32>,
) -> Matrix4<f32> {
    let linear = cgmath::Matrix3::from_cols(acc.x.truncate(), acc.y.truncate(), acc.z.truncate());
    let turned = view_rotation_inverse(view_matrix) * linear;
    Matrix4::from_translation(acc.w.truncate()) * Matrix4::from(turned)
}

/// The view's rotation, inverted: its transpose (see [`billboard_xform`]).
fn view_rotation_inverse(view_matrix: &Matrix4<f32>) -> cgmath::Matrix3<f32> {
    cgmath::Matrix3::from_cols(
        view_matrix.x.truncate(),
        view_matrix.y.truncate(),
        view_matrix.z.truncate(),
    )
    .transpose()
}

/// A facing text leaf's placement: its origin where `acc` puts it, its axes
/// the view's right, up and back, each scaled as `acc` scales it — so no
/// rotation above it (a turning unit) can turn it away from the camera.
pub(crate) fn facing_xform(acc: &Matrix4<f32>, view_matrix: &Matrix4<f32>) -> Matrix4<f32> {
    use cgmath::InnerSpace;
    let scale = cgmath::Matrix3::from_diagonal(cgmath::vec3(
        acc.x.truncate().magnitude(),
        acc.y.truncate().magnitude(),
        acc.z.truncate().magnitude(),
    ));
    let turned = view_rotation_inverse(view_matrix) * scale;
    Matrix4::from_translation(acc.w.truncate()) * Matrix4::from(turned)
}

#[cfg(test)]
mod billboard_xform_tests {
    use super::billboard_xform;
    use cgmath::{vec3, Deg, Matrix4, Point3, SquareMatrix, Vector4};

    fn assert_vec4_near(a: Vector4<f32>, b: Vector4<f32>) {
        for (x, y) in [(a.x, b.x), (a.y, b.y), (a.z, b.z), (a.w, b.w)] {
            assert!((x - y).abs() < 1e-5, "{a:?} != {b:?}");
        }
    }

    #[test]
    fn identity_view_is_identity() {
        let acc = Matrix4::from_translation(vec3(3.0, -2.0, 7.0))
            * Matrix4::from_angle_z(Deg(30.0))
            * Matrix4::from_nonuniform_scale(2.0, 0.5, 1.0);
        let out = billboard_xform(&acc, &Matrix4::identity());
        assert_vec4_near(out.x, acc.x);
        assert_vec4_near(out.y, acc.y);
        assert_vec4_near(out.z, acc.z);
        assert_vec4_near(out.w, acc.w);
    }

    #[test]
    fn camera_on_x_turns_the_quad_normal_to_x() {
        // Camera at +X looking at the origin: the quad's local +Z normal must
        // come out along world +X (toward the camera).
        let view = Matrix4::look_at_rh(
            Point3::new(10.0, 0.0, 0.0),
            Point3::new(0.0, 0.0, 0.0),
            vec3(0.0, 1.0, 0.0),
        );
        let out = billboard_xform(&Matrix4::identity(), &view);
        let n = out * Vector4::new(0.0, 0.0, 1.0, 0.0);
        assert_vec4_near(n, Vector4::new(1.0, 0.0, 0.0, 0.0));
    }

    #[test]
    fn facing_text_ignores_a_rotated_parent() {
        // A label on a unit turned 90° about Y, scaled 2: it still reads
        // along the view's right and up, twice as large, where it was put.
        let view = Matrix4::look_at_rh(
            Point3::new(4.0, 2.0, 9.0),
            Point3::new(0.0, 0.0, 0.0),
            vec3(0.0, 1.0, 0.0),
        );
        let acc = Matrix4::from_translation(vec3(1.0, 2.0, 3.0))
            * Matrix4::from_angle_y(Deg(90.0))
            * Matrix4::from_scale(2.0);
        let out = super::facing_xform(&acc, &view);
        assert_vec4_near(out.w, acc.w);
        // In view space the local axes are the camera's right, up and back.
        let in_view = view * out;
        assert_vec4_near(in_view.x, Vector4::new(2.0, 0.0, 0.0, 0.0));
        assert_vec4_near(in_view.y, Vector4::new(0.0, 2.0, 0.0, 0.0));
        assert_vec4_near(in_view.z, Vector4::new(0.0, 0.0, 2.0, 0.0));
    }

    #[test]
    fn translation_is_preserved_exactly() {
        let acc = Matrix4::from_translation(vec3(123.0, -4.5, 0.25));
        let view = Matrix4::look_at_rh(
            Point3::new(5.0, 8.0, -3.0),
            Point3::new(0.0, 1.0, 0.0),
            vec3(0.0, 1.0, 0.0),
        );
        let out = billboard_xform(&acc, &view);
        assert_vec4_near(out.w, acc.w);
    }

    #[test]
    fn rotate_z_survives_as_screen_plane_spin() {
        // Under ANY view, a local Z-rotation must keep the quad's corners in
        // the plane spanned by the (billboarded) local X/Y axes — i.e. the Z
        // rotation composes INSIDE the view alignment instead of tilting it.
        let view = Matrix4::look_at_rh(
            Point3::new(4.0, 2.0, 9.0),
            Point3::new(0.0, 0.0, 0.0),
            vec3(0.0, 1.0, 0.0),
        );
        let plain = billboard_xform(&Matrix4::identity(), &view);
        let spun = billboard_xform(&Matrix4::from_angle_z(Deg(90.0)), &view);
        // 90° spin: spun X axis == plain Y axis, spun Y axis == -plain X.
        assert_vec4_near(spun * Vector4::unit_x(), plain * Vector4::unit_y());
        assert_vec4_near(spun * Vector4::unit_y(), -(plain * Vector4::unit_x()));
        // The normal is untouched by an in-plane spin.
        assert_vec4_near(spun * Vector4::unit_z(), plain * Vector4::unit_z());
    }

    #[test]
    fn nonuniform_scale_reads_as_screen_plane_size() {
        let view = Matrix4::look_at_rh(
            Point3::new(0.0, 0.0, 5.0),
            Point3::new(0.0, 0.0, 0.0),
            vec3(0.0, 1.0, 0.0),
        );
        let out = billboard_xform(&Matrix4::from_nonuniform_scale(3.0, 0.5, 1.0), &view);
        let plain = billboard_xform(&Matrix4::identity(), &view);
        assert_vec4_near(out * Vector4::unit_x(), plain * Vector4::unit_x() * 3.0);
        assert_vec4_near(out * Vector4::unit_y(), plain * Vector4::unit_y() * 0.5);
    }
}

pub fn sort_back_to_front(draws: &mut [TransparentDraw<'_>], view_matrix: &Matrix4<f32>) {
    let view_depth = |draw: &TransparentDraw<'_>| {
        let c = draw.centroid;
        (view_matrix * cgmath::vec4(c.x, c.y, c.z, 1.0)).z
    };
    draws.sort_by(|a, b| view_depth(a).total_cmp(&view_depth(b)));
}

impl Scene3D {
    pub fn cube() -> Self {
        Scene3D {
            obj: SceneObject::Geometry(Shape::Cube),
            xform: Matrix4::identity(),
        }
    }

    pub fn sphere() -> Self {
        Scene3D {
            obj: SceneObject::Geometry(Shape::Sphere),
            xform: Matrix4::identity(),
        }
    }

    pub fn quad() -> Self {
        Scene3D {
            obj: SceneObject::Geometry(Shape::Quad),
            xform: Matrix4::identity(),
        }
    }

    pub fn plane() -> Self {
        Scene3D {
            obj: SceneObject::Geometry(Shape::Plane),
            xform: Matrix4::identity(),
        }
    }

    /// `Scene.text` / `Scene.textBlock` / `Scene.textMono` — see [`Shape::Text`].
    pub fn text(text: impl Into<String>, layout: text_layout::TextLayout) -> Self {
        Scene3D {
            obj: SceneObject::Geometry(Shape::Text {
                text: text.into(),
                layout,
            }),
            xform: Matrix4::identity(),
        }
    }

    /// `Scene.facing`: every text leaf in the subtree turns to the camera —
    /// see [`SceneObject::Facing`].
    pub fn facing(self) -> Self {
        match self.obj {
            // A group (what every transform builds) turns in place: no node.
            SceneObject::Group(items) => Scene3D {
                obj: SceneObject::Facing(items),
                xform: self.xform,
            },
            obj => Scene3D {
                obj: SceneObject::Facing(vec![Scene3D { obj, xform: self.xform }]),
                xform: Matrix4::identity(),
            },
        }
    }

    /// `Scene.billboard`: a camera-facing unit quad — see [`Shape::Billboard`].
    pub fn billboard() -> Self {
        Scene3D {
            obj: SceneObject::Geometry(Shape::Billboard),
            xform: Matrix4::identity(),
        }
    }

    pub fn cylinder() -> Self {
        Scene3D {
            obj: SceneObject::Geometry(Shape::Cylinder),
            xform: Matrix4::identity(),
        }
    }

    pub fn model(model: ModelDescription) -> Self {
        Scene3D {
            obj: SceneObject::Model(model),
            xform: Matrix4::identity(),
        }
    }

    pub fn terrain(terrain: crate::terrain::TerrainDescription) -> Self {
        Scene3D {
            obj: SceneObject::Terrain(Box::new(terrain)),
            xform: Matrix4::identity(),
        }
    }

    /// `Scene.instanced`: stamp `template` once per instance — see
    /// [`SceneObject::Instanced`].
    pub fn instanced(template: Scene3D, instances: impl Into<InstanceList>) -> Self {
        Scene3D {
            obj: SceneObject::Instanced {
                template: Box::new(template),
                instances: instances.into(),
                paints: None,
            },
            xform: Matrix4::identity(),
        }
    }

    /// `Scene.instancedPaint`: [`Scene3D::instanced`] with one paint per
    /// instance (the caller checks the lengths match).
    pub fn instanced_painted(
        template: Scene3D,
        instances: impl Into<InstanceList>,
        paints: impl Into<PaintList>,
    ) -> Self {
        let mut scene = Scene3D::instanced(template, instances);
        if let SceneObject::Instanced { paints: slot, .. } = &mut scene.obj {
            *slot = Some(paints.into());
        }
        scene
    }

    /// `Scene.keepResident`: keep `items`' GPU resources resident, drawing
    /// nothing — see [`SceneObject::Resident`].
    pub fn keep_resident(items: Vec<Scene3D>) -> Self {
        Scene3D {
            obj: SceneObject::Resident(items),
            xform: Matrix4::identity(),
        }
    }

    /// Set the animation expression on every `Model` node in this subtree —
    /// `Scene.animate`'s semantics. Piping right after `Scene.model` targets
    /// that one model; applying over a group animates each model in it.
    pub fn with_animation(mut self, expr: crate::anim::AnimExpr) -> Self {
        self.for_each_model(&mut |model| model.animation = Some(expr.clone()));
        self
    }

    /// Draw only the named parts of every glTF model in this subtree —
    /// `Scene.modelParts`. Nested selections intersect: a part draws only if
    /// every enclosing call names it. Models built from data have no parts
    /// and stay whole.
    pub fn with_parts(mut self, names: Vec<String>) -> Self {
        self.for_each_model(&mut |model| {
            if matches!(model.handle, ModelHandle::File(_)) {
                model.parts.push(names.clone());
            }
        });
        self
    }

    /// Replace every lightmapped static model's lightmap texture in this
    /// subtree — `Scene.withLightmap`. Other models are left as they are.
    pub fn with_lightmap(mut self, texture: TextureDescription) -> Self {
        self.for_each_model(&mut |model| {
            let ModelHandle::Data(data) = &model.handle else { return };
            if data.source().lightmap.is_none() {
                return;
            }
            model.overrides.retain(|(_, o)| !matches!(o, MeshOverride::Lightmap(_)));
            model
                .overrides
                .push((MeshSelector::All, MeshOverride::Lightmap(texture.clone())));
        });
        self
    }

    /// Apply `f` to every `Model` node in this subtree, including an
    /// instanced template (every stamped copy gets the change).
    fn for_each_model(&mut self, f: &mut impl FnMut(&mut ModelDescription)) {
        // A shared (memoized) subtree is copied out before it is edited.
        if matches!(self.obj, SceneObject::Shared(_)) {
            let shared = std::mem::replace(&mut self.obj, SceneObject::Group(Vec::new()));
            self.obj = shared.into_resolved();
        }
        match &mut self.obj {
            SceneObject::Model(description) => f(description),
            SceneObject::Group(items)
            | SceneObject::Material(_, items)
            | SceneObject::Opacity(_, items)
            | SceneObject::Cells(_, items)
            | SceneObject::CastShadows(_, items)
            | SceneObject::Daylight(_, items)
            | SceneObject::Resident(items)
            | SceneObject::Facing(items) => {
                items.iter_mut().for_each(|item| item.for_each_model(f))
            }
            SceneObject::Instanced { template, .. } => template.for_each_model(f),
            SceneObject::Geometry(_) | SceneObject::Terrain(_) => {}
            SceneObject::Shared(_) => unreachable!("resolved"),
        }
    }

    /// Whether a `mode` blend material is in this subtree (templates
    /// included, `Scene.opacity` subtrees not): what an expanded instanced
    /// template queues.
    fn has_blend(&self, mode: BlendMode) -> bool {
        match self.obj.resolved() {
            SceneObject::Material(material, items) => {
                material.blend_mode() == Some(mode) || items.iter().any(|i| i.has_blend(mode))
            }
            SceneObject::Group(items)
            | SceneObject::Cells(_, items)
            | SceneObject::CastShadows(_, items)
            | SceneObject::Daylight(_, items)
            | SceneObject::Resident(items)
            | SceneObject::Facing(items) => items.iter().any(|i| i.has_blend(mode)),
            SceneObject::Instanced { template, .. } => template.has_blend(mode),
            // Under `Scene.opacity` a blend material draws nothing.
            SceneObject::Opacity(..) | SceneObject::Geometry(_) | SceneObject::Terrain(_) => false,
            SceneObject::Model(description) => mode == BlendMode::Additive && has_layers(description),
            SceneObject::Shared(_) => unreachable!("resolved"),
        }
    }

    /// Whether this subtree contains any [`SceneObject::Opacity`] node — the
    /// cheap guard that keeps the transparent pass (collect + sort + a second
    /// walk) entirely off the frame path of every scene that never calls
    /// `Scene.opacity`. Short-circuits, allocates nothing, does no matrix math.
    pub fn has_opacity(&self) -> bool {
        match self.obj.resolved() {
            SceneObject::Opacity(..) => true,
            // Translucency under a blend material draws nothing.
            SceneObject::Material(material, _) if material.blend_mode().is_some() => false,
            SceneObject::Group(items)
            | SceneObject::Material(_, items)
            | SceneObject::Cells(_, items)
            | SceneObject::CastShadows(_, items)
            | SceneObject::Daylight(_, items)
            | SceneObject::Facing(items) => items.iter().any(Scene3D::has_opacity),
            // The prelude rejects `Scene.opacity` inside a template, so an
            // instanced node is opaque; an OUTER `Scene.opacity` wrapping it
            // is seen at that outer node like any other subtree.
            // Nothing under a resident node draws, translucent or not.
            SceneObject::Geometry(_)
            | SceneObject::Model(_)
            | SceneObject::Terrain(_)
            | SceneObject::Instanced { .. }
            | SceneObject::Resident(_) => false,
            SceneObject::Shared(_) => unreachable!("resolved"),
        }
    }

    /// Accumulate the world-space origins of this subtree's drawable leaves.
    ///
    /// `world` is the PARENT's accumulated matrix; this node's own `xform`
    /// composes on the way in, matching [`Scene3D::render`] — INCLUDING its
    /// quirk that a `Material` node ignores its own `xform` (which is why the
    /// prelude wraps every transform in a `Group`). Composing it here would
    /// sort a translucent subtree by a position the opaque pass never draws it
    /// at.
    fn accumulate_leaf_origins(
        &self,
        world: &Matrix4<f32>,
        sum: &mut cgmath::Vector3<f32>,
        count: &mut u32,
    ) {
        match self.obj.resolved() {
            SceneObject::Material(_, items) => {
                for item in items {
                    item.accumulate_leaf_origins(world, sum, count);
                }
            }
            SceneObject::Group(items)
            | SceneObject::Opacity(_, items)
            | SceneObject::Cells(_, items)
            | SceneObject::CastShadows(_, items)
            | SceneObject::Daylight(_, items)
            | SceneObject::Facing(items) => {
                let w = world * self.xform;
                for item in items {
                    item.accumulate_leaf_origins(&w, sum, count);
                }
            }
            SceneObject::Geometry(_) | SceneObject::Model(_) | SceneObject::Terrain(_) => {
                *sum += (world * self.xform).w.truncate();
                *count += 1;
            }
            // Draws nothing, so it has no drawn leaves.
            SceneObject::Resident(_) => {}
            // Each copy contributes its template's leaf origins under its own
            // instance transform — the same walk the stamp expansion would
            // produce, so a translucent wrapper around an instanced node sorts
            // by the batch's true centroid even for transformed templates.
            SceneObject::Instanced {
                template,
                instances,
                ..
            } => {
                let w = world * self.xform;
                for instance in instances.iter() {
                    template.accumulate_leaf_origins(&(w * instance.matrix()), sum, count);
                }
            }
            SceneObject::Shared(_) => unreachable!("resolved"),
        }
    }

    /// This subtree's SORT CENTROID: the mean world-space ORIGIN of its
    /// drawable leaves (geometry / model / terrain nodes), i.e. the translation
    /// of each leaf's accumulated matrix.
    ///
    /// Deliberately not a bounding-box or vertex centroid — nothing here has
    /// been loaded, and a mesh's extent is unknown until it is. A childless
    /// subtree falls back to its own origin.
    pub fn leaf_centroid(&self, world: &Matrix4<f32>) -> cgmath::Vector3<f32> {
        let mut sum = cgmath::Vector3::new(0.0, 0.0, 0.0);
        let mut count = 0u32;
        self.accumulate_leaf_origins(world, &mut sum, &mut count);
        if count == 0 {
            (world * self.xform).w.truncate()
        } else {
            sum / count as f32
        }
    }

    /// Collect the OUTERMOST [`SceneObject::Opacity`] nodes of this subtree —
    /// the units the transparent pass sorts and draws.
    ///
    /// Each entry carries the node, the matrix accumulated ABOVE it (so
    /// rendering the node reproduces the opaque walk exactly), the innermost
    /// enclosing material description, and the node's sort centroid. Nested
    /// opacities are NOT separate entries: they are drawn inside their
    /// outermost ancestor, multiplying its alpha. That is the honest sorting
    /// granularity — see [`TransparentDraw`].
    pub fn collect_transparent<'a>(
        &'a self,
        world: &Matrix4<f32>,
        material: Option<&'a MaterialDescription>,
        out: &mut Vec<TransparentDraw<'a>>,
    ) {
        self.collect_transparent_in(world, material, TextState::ROOT, 1.0, out)
    }

    fn collect_transparent_in<'a>(
        &'a self,
        world: &Matrix4<f32>,
        material: Option<&'a MaterialDescription>,
        text: TextState,
        daylight: f32,
        out: &mut Vec<TransparentDraw<'a>>,
    ) {
        match self.obj.resolved() {
            SceneObject::Opacity(..) => {
                let centroid = self.leaf_centroid(world);
                out.push(TransparentDraw {
                    node: self,
                    parent_world: *world,
                    material,
                    centroid,
                    text,
                    daylight,
                });
            }
            SceneObject::Group(items)
            | SceneObject::Cells(_, items)
            | SceneObject::CastShadows(_, items) => {
                let w = world * self.xform;
                for item in items {
                    item.collect_transparent_in(&w, material, text, daylight, out);
                }
            }
            SceneObject::Daylight(amount, items) => {
                let w = world * self.xform;
                for item in items {
                    item.collect_transparent_in(&w, material, text, *amount, out);
                }
            }
            SceneObject::Facing(items) => {
                let w = world * self.xform;
                for item in items {
                    item.collect_transparent_in(&w, material, TextState { facing: true, ..text }, daylight, out);
                }
            }
            // A `Material` node's own `xform` is ignored by `Scene3D::render`
            // (see `accumulate_leaf_origins`), so it must be ignored here too.
            SceneObject::Material(next_material, _) if next_material.blend_mode().is_some() => {}
            SceneObject::Material(next_material, items) => {
                let color = next_material.constant_color().unwrap_or(text.color);
                for item in items {
                    item.collect_transparent_in(world, Some(next_material), TextState { color, ..text }, daylight, out);
                }
            }
            SceneObject::Geometry(_)
            | SceneObject::Model(_)
            | SceneObject::Terrain(_)
            | SceneObject::Instanced { .. }
            | SceneObject::Resident(_) => {}
            SceneObject::Shared(_) => unreachable!("resolved"),
        }
    }

    pub fn transform(self, xform: Matrix4<f32>) -> Self {
        Scene3D {
            xform: self.xform * xform,
            ..self
        }
    }

    pub fn scale_x(self, x: f32) -> Self {
        self.transform(Matrix4::from_nonuniform_scale(x, 1.0, 1.0))
    }
    pub fn scale_y(self, y: f32) -> Self {
        self.transform(Matrix4::from_nonuniform_scale(1.0, y, 1.0))
    }
    pub fn scale_z(self, z: f32) -> Self {
        self.transform(Matrix4::from_nonuniform_scale(1.0, 1.0, z))
    }

    pub fn translate_x(self, x: f32) -> Self {
        self.transform(Matrix4::from_translation(vec3(x, 0.0, 0.0)))
    }

    pub fn translate_y(self, y: f32) -> Self {
        self.transform(Matrix4::from_translation(vec3(0.0, y, 0.0)))
    }

    pub fn translate_z(self, z: f32) -> Self {
        self.transform(Matrix4::from_translation(vec3(0.0, 0.0, z)))
    }

    pub fn rotate_x(self, ang: Angle) -> Self {
        self.transform(Matrix4::from_angle_x(ang))
    }
    pub fn rotate_y(self, ang: Angle) -> Self {
        self.transform(Matrix4::from_angle_y(ang))
    }
    pub fn rotate_z(self, ang: Angle) -> Self {
        self.transform(Matrix4::from_angle_z(ang))
    }

    pub fn render(
        &self,
        render_context: &RenderContext,
        scene_context: &SceneContext,
        world_matrix: &Matrix4<f32>,
        projection_matrix: &Matrix4<f32>,
        view_matrix: &Matrix4<f32>,
        current_material: &Box<dyn Material>,
    ) {
        self.walk(
            render_context,
            scene_context,
            world_matrix,
            projection_matrix,
            view_matrix,
            current_material,
            None,
        )
    }

    /// [`Self::render`], queueing the blend materials it reaches (and would
    /// draw: not portal-hidden) for the blend pass instead of skipping them.
    /// The opaque forward walk's entry point.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_queueing_blends<'s>(
        &'s self,
        render_context: &RenderContext,
        scene_context: &SceneContext,
        world_matrix: &Matrix4<f32>,
        projection_matrix: &Matrix4<f32>,
        view_matrix: &Matrix4<f32>,
        current_material: &Box<dyn Material>,
        queue: &BlendQueue<'s>,
    ) {
        self.walk(
            render_context,
            scene_context,
            world_matrix,
            projection_matrix,
            view_matrix,
            current_material,
            Some(queue),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn walk<'s>(
        &'s self,
        render_context: &RenderContext,
        scene_context: &SceneContext,
        world_matrix: &Matrix4<f32>,
        projection_matrix: &Matrix4<f32>,
        view_matrix: &Matrix4<f32>,
        current_material: &Box<dyn Material>,
        queue: Option<&BlendQueue<'s>>,
    ) {
        // Under `Scene.castShadows(false, …)` a leaf casts nothing; its forward
        // draw keeps it resident. Instanced nodes decide in their own arm.
        if render_context.shadow_off.get()
            && matches!(self.obj.resolved(), SceneObject::Geometry(_) | SceneObject::Model(_))
        {
            return;
        }

        let skinning_data = vec![];

        // A pass/mode can replace every node's own material with one shared
        // shader: the depth pass (filling a shadow map) uses DepthMaterial for
        // all geometry; the normals debug mode uses NormalDebugMaterial. The
        // depth override also keeps the lit shader from sampling the shadow map
        // while it is being written.
        let depth_pass = render_context.render_pass == RenderPass::DepthOnly;
        let override_material: Option<Box<dyn Material>> = if depth_pass {
            let mut m = DepthMaterial::create();
            m.initialize(render_context);
            Some(m)
        } else {
            match render_context.debug_render_mode {
                // Physics and Transparent preserve authored materials. Physics
                // adds a separate line pass; Transparent changes blending and
                // resets depth around the scene pass.
                DebugRenderMode::Default
                | DebugRenderMode::Transparent
                | DebugRenderMode::Physics => None,
                DebugRenderMode::Normals => {
                    let mut m = NormalDebugMaterial::create();
                    m.initialize(render_context);
                    Some(m)
                }
                DebugRenderMode::Tangents => {
                    let mut m = TangentDebugMaterial::create();
                    m.initialize(render_context);
                    Some(m)
                }
            }
        };
        let geometry_material = override_material.as_ref().unwrap_or(current_material);

        // A portal-hidden primitive has no GPU residency to keep: skip it.
        if scene_context.portal_hidden.get()
            && matches!(self.obj.resolved(), SceneObject::Geometry(shape) if !matches!(shape, Shape::Mesh { .. }))
        {
            return;
        }
        // A blend pass draws leaves only inside the blend material it draws,
        // and a rig's layers.
        if let Some(stage) = render_context.blend_stage.filter(|_| !render_context.blend_inside.get()) {
            match self.obj.resolved() {
                SceneObject::Geometry(_) | SceneObject::Terrain(_) => return,
                SceneObject::Model(description) if stage != BlendMode::Additive || !has_layers(description) => return,
                _ => {}
            }
        }

        match self.obj.resolved() {
            SceneObject::Model(ModelDescription {
                handle: ModelHandle::Data(data),
                overrides,
                ..
            }) if data.is_static() => draw_static_model(
                render_context,
                scene_context,
                data,
                overrides.iter().find_map(|(_, o)| match o {
                    MeshOverride::Lightmap(texture) => Some(texture),
                    _ => None,
                }),
                &(world_matrix * self.xform),
                projection_matrix,
                view_matrix,
                override_material.as_deref(),
            ),
            SceneObject::Model(model_description) => {
                // While the primary streams in, an `Asset.whilePending`
                // chain renders its first loaded placeholder instead of
                // the empty fallback (chainless models resolve exactly
                // like the old `get()`).
                let (hydrated_model, str, selected) =
                    resolve_handle_for_draw(render_context, scene_context, model_description);
                // Resolving kept it resident; portal-hidden, skip the pose too.
                if scene_context.portal_hidden.get() {
                    scene_context.keep_model_texture(render_context.gl, &model_description.handle);
                    return;
                }

                if let Some(queue) = queue.filter(|_| has_layers(model_description)) {
                    queue.push(self, world_matrix, BlendMode::Additive, scene_context);
                }

                let matrix = world_matrix * self.xform;

                // Skinned models pay for the joint-matrix uniform array;
                // static models (no skeleton) render with the lit model
                // material in a lit frame and the basic (albedo)
                // material in an unlit one. In a debug render mode, both swap to
                // the matching diagnostic material (the skinned variant
                // deforms the normal by the joint blend).
                let is_skinned = hydrated_model.skeleton.get_joint_count() > 0;
                let debug_override = !matches!(
                    render_context.debug_render_mode,
                    DebugRenderMode::Default
                        | DebugRenderMode::Transparent
                        | DebugRenderMode::Physics
                );
                // In the depth pass, draw the model with a depth material
                // that still skins (so animated models cast a correctly
                // deforming shadow), else the lit material or the matching
                // diagnostic material (skinned variants deform the
                // normal/tangent by the joint blend).
                let mut model_material: Box<dyn Material> = match (depth_pass, is_skinned) {
                    (true, true) => SkinnedDepthMaterial::create(),
                    (true, false) => DepthMaterial::create(),
                    (false, _) => match render_context.debug_render_mode {
                        DebugRenderMode::Default
                        | DebugRenderMode::Transparent
                        | DebugRenderMode::Physics
                            if is_skinned =>
                        {
                            SkinnedMaterial::create()
                        }
                        // A static model is lit like any lit surface
                        // when the frame HAS lights; an unlit frame
                        // (`Frame.create`) still draws its albedo,
                        // where lit shading would turn it black.
                        DebugRenderMode::Default
                        | DebugRenderMode::Transparent
                        | DebugRenderMode::Physics
                            if !render_context.lights.is_empty() =>
                        {
                            LitMaterial::model()
                        }
                        DebugRenderMode::Default
                        | DebugRenderMode::Transparent
                        | DebugRenderMode::Physics => BasicMaterial::create(),
                        DebugRenderMode::Normals if is_skinned => {
                            SkinnedNormalDebugMaterial::create()
                        }
                        DebugRenderMode::Normals => NormalDebugMaterial::create(),
                        DebugRenderMode::Tangents if is_skinned => {
                            SkinnedTangentDebugMaterial::create()
                        }
                        DebugRenderMode::Tangents => TangentDebugMaterial::create(),
                    },
                };
                model_material.initialize(&render_context);

                // The pose depends only on the model + expression, so
                // evaluate it once per model (a blend samples every
                // clip in the expression) and share it across meshes.
                let (joints, posed) = if is_skinned {
                    cached_pose_joints(
                        render_context,
                        scene_context,
                        &hydrated_model,
                        model_description,
                        selected,
                        str,
                    )
                } else {
                    (Arc::from([]), None)
                };

                // `Scene.modelParts`: unselected parts draw in no pass.
                for mesh in hydrated_model
                    .meshes
                    .iter()
                    .filter(|mesh| draws_mesh(model_description, selected, mesh) && draws_layer(render_context, mesh))
                {
                    // Go through selectors, and adjust
                    // let override_material_description = Some(MaterialDescription::Texture(
                    //     TextureDescription::File("vr_glove_color.jpg".to_string()),
                    // ));

                    let mut override_material_description: Option<&MaterialDescription> =
                        None;

                    // glTF 2.0: "When a mesh is skinned, the transform
                    // of the node that references the mesh MUST be
                    // ignored; only the joint transforms apply." The
                    // skeleton already carries the full chain up to
                    // the scene root, so a skinned mesh takes only the
                    // Scene-graph transform; static meshes keep their
                    // node transform. This matrix also feeds the
                    // depth/shadow pass (the material choice above),
                    // so shadows agree with the main pass.
                    let mut matrix = match is_skinned {
                        true => matrix,
                        false => matrix * mesh.transform,
                    };

                    for (_selector, override_) in &model_description.overrides {
                        match override_ {
                            MeshOverride::Material(material) => {
                                override_material_description = Some(material);
                            }
                            MeshOverride::Transform(xform) => {
                                matrix = matrix * xform;
                            }
                            // Static models only; they draw above.
                            MeshOverride::Lightmap(_) => {}
                        }
                    }

                    // A debug render mode or the depth pass overrides
                    // everything — ignore per-mesh material selectors so
                    // the whole model is drawn with the override material.
                    if debug_override || depth_pass {
                        override_material_description = None;
                    }

                    // A skinned draw tests the posed bounds (unknown: draw); a
                    // material override draws the mesh unskinned.
                    let skinned_draw = is_skinned && override_material_description.is_none();
                    let bounds = if skinned_draw { posed } else { Some(mesh.bounds.local) };
                    if bounds.is_some_and(|bounds| {
                        scene_context.culled(projection_matrix, view_matrix, &matrix, &bounds)
                    }) {
                        continue;
                    }

                    if let Some(material_description) = override_material_description {
                        let material =
                            material_description.get(render_context, scene_context);

                        material.draw_opaque(
                            &render_context,
                            projection_matrix,
                            view_matrix,
                            &matrix,
                            &[],
                        );
                    } else {
                        // The depth and reflection materials sample no albedo.
                        if !depth_pass && !matches!(mesh.layer, Some(GroupLayer::Reflection(_))) {
                            bind_model_base_color(
                                mesh,
                                render_context,
                                scene_context,
                            );
                        }
                        // The depth and diagnostic materials draw unlit
                        // meshes like the rest.
                        let reflection;
                        let material: &dyn Material = match mesh.layer {
                            _ if depth_pass || debug_override => model_material.as_ref(),
                            Some(GroupLayer::Reflection(base)) => {
                                let mut material = ReflectionMaterial::skinned(base);
                                material.initialize(render_context);
                                reflection = material;
                                &reflection
                            }
                            _ if mesh.unlit => &SkinnedMaterial::UNLIT,
                            _ => model_material.as_ref(),
                        };
                        material.draw_opaque(
                            &render_context,
                            projection_matrix,
                            view_matrix,
                            &matrix,
                            &joints,
                        );
                    };

                    // TODO: Bring back drawing
                    mesh.mesh.draw(&render_context.gl);
                    if is_skinned {
                        crate::gpu_counters::gpu_counters().skinned_drawn();
                    }
                }
            }

            // The dedicated GPU terrain path is initialized and drawn here;
            // keeping it as its own scene leaf (rather than a giant
            // `Shape::Heightmap`) lets rendering choose LOD without changing
            // the pure scene description. Terrain receives the forward
            // pass's shadows but does not yet render into the shadow map.
            SceneObject::Terrain(terrain) if !depth_pass && !scene_context.resident_only.get() => {
                let xform = world_matrix * self.xform;
                scene_context.draw_terrain(
                    render_context,
                    terrain,
                    &xform,
                    projection_matrix,
                    view_matrix,
                );
            }
            SceneObject::Terrain(_) => {}

            SceneObject::Material(material_description, items) => {
                // A blend material draws only in its blend pass: the opaque
                // walk queues it (a portal-hidden one walks on, drawing
                // nothing but keeping its resources resident); every other
                // pass skips it, so it casts no shadow. Inside it, nested
                // materials only change the color.
                let mut entered_blend = false;
                let mut hidden_blend = None;
                if let Some(mode) = material_description.blend_mode() {
                    match render_context.blend_stage {
                        // Terrain, which a hidden cell still draws, is skipped.
                        None if scene_context.portal_hidden.get() && !depth_pass => {
                            hidden_blend = Some(scene_context.resident_only.replace(true));
                        }
                        None => {
                            if let Some(queue) = queue {
                                queue.push(self, world_matrix, mode, scene_context);
                            }
                            return;
                        }
                        Some(_) if render_context.blend_inside.get() => {}
                        Some(stage) if stage == mode => {
                            entered_blend = true;
                            render_context.blend_inside.set(true);
                        }
                        Some(_) => return,
                    }
                }
                let material = material_description.get(render_context, scene_context);
                let outer_text = scene_context.text_state.get();
                if let Some(color) = material_description.constant_color() {
                    scene_context.text_state.set(TextState { color, ..outer_text });
                }
                // The 3D forward pass is otherwise fully opaque — every shader
                // already writes an alpha, but nothing blends it. A material
                // whose constant color is translucent switches blending on for
                // its own subtree and back off after.
                //
                // Only the runtime's own overlays reach this: the Functor Lang
                // prelude cannot express a translucent 3D material (Color.rgb
                // has no alpha channel), so `color_alpha() < 1` in the 3D pass
                // means the extrapolation preview's presence ramp
                // (`trajectory::scale_presence`) or its age fade. `pass_blends`
                // covers the passes that already own the blend state (2D
                // sprites, transparent debug) so the restore can't clobber them.
                //
                // KNOWN LIMITATION (Tier A): there is no depth prepass or
                // back-to-front sort, so overlapping translucent overlay parts
                // — a mark's crossed arrowheads and its sphere core — blend
                // twice and read slightly denser where they overlap.
                //
                // The Tier B pass the earlier note promised now EXISTS as
                // `renderer::transparent_pass` (deferred, sorted, shadowless),
                // but it is reached only through `SceneObject::Opacity`, and
                // Tier A deliberately stays: this path is the ALPHA-IN-THE-
                // MATERIAL route, which is what the extrapolation overlay
                // builds (`trajectory::faded_material` rewrites each copy's own
                // material) and what the age fade varies PER LEAF. Routing it
                // through `Opacity` would mean one alpha for a whole subtree,
                // losing the per-copy ramp the overlay is made of. The two
                // mechanisms therefore compose rather than compete — inside a
                // `Scene.opacity` subtree the transparent pass owns the blend
                // state (`pass_blends`), so this branch stands down and the
                // node's constant alpha wins.
                // Only the node that transitions blending OFF→ON restores it:
                // `Material` nodes nest, so an inner translucent material must
                // not disable blending out from under the outer subtree's
                // remaining siblings.
                let blend = !depth_pass
                    && !render_context.pass_blends
                    && !render_context.blend_active.get()
                    && material_description
                        .color_alpha()
                        .is_some_and(|alpha| alpha < 1.0);
                if blend {
                    render_context.blend_active.set(true);
                    unsafe {
                        render_context.gl.enable(glow::BLEND);
                        render_context.gl.blend_func_separate(
                            glow::SRC_ALPHA,
                            glow::ONE_MINUS_SRC_ALPHA,
                            glow::ONE,
                            glow::ONE_MINUS_SRC_ALPHA,
                        );
                    }
                }
                for item in items.into_iter() {
                    item.walk(
                        &render_context,
                        &scene_context,
                        &world_matrix,
                        &projection_matrix,
                        &view_matrix,
                        &material,
                        queue,
                    )
                }
                if blend {
                    render_context.blend_active.set(false);
                    unsafe {
                        render_context.gl.disable(glow::BLEND);
                    }
                }
                if entered_blend {
                    render_context.blend_inside.set(false);
                }
                if let Some(resident) = hidden_blend {
                    scene_context.resident_only.set(resident);
                }
                scene_context.text_state.set(outer_text);
            }

            SceneObject::Group(items) => {
                let new_world_matrix = world_matrix * self.xform;
                for item in items.into_iter() {
                    item.walk(
                        &render_context,
                        &scene_context,
                        &new_world_matrix,
                        &projection_matrix,
                        &view_matrix,
                        current_material,
                        queue,
                    )
                }
            }

            // `Scene.opacity`. What happens here is the pass's choice — see
            // [`OpacityStage`]. The alpha itself never touches a material or a
            // shader: the transparent pass blends with a CONSTANT_ALPHA
            // equation and this node just programs `glBlendColor`, so opacity
            // applies uniformly to every surface below it (colors, textures,
            // lit models, terrain) without cloning a single shader.
            SceneObject::Opacity(alpha, items) => {
                let stage = if depth_pass {
                    // A translucent subtree contributes no shadow.
                    crate::OpacityStage::Defer
                } else {
                    render_context.opacity_stage
                };
                if stage == crate::OpacityStage::Defer {
                    return;
                }
                let new_world_matrix = world_matrix * self.xform;
                let previous = render_context.opacity.get();
                let blend = stage == crate::OpacityStage::Draw;
                if blend {
                    // Nested opacities multiply.
                    let accumulated = previous * alpha;
                    // Fully transparent: every fragment would blend to a no-op
                    // write, so skip the subtree instead of rasterizing it. A
                    // fade-out that reaches zero costs nothing to keep drawing.
                    if accumulated == 0.0 {
                        return;
                    }
                    render_context.opacity.set(accumulated);
                    unsafe {
                        render_context.gl.blend_color(0.0, 0.0, 0.0, accumulated);
                    }
                }
                for item in items.into_iter() {
                    item.walk(
                        &render_context,
                        &scene_context,
                        &new_world_matrix,
                        &projection_matrix,
                        &view_matrix,
                        current_material,
                        queue,
                    )
                }
                if blend {
                    render_context.opacity.set(previous);
                    unsafe {
                        render_context.gl.blend_color(0.0, 0.0, 0.0, previous);
                    }
                }
            }
            SceneObject::Cells(node, items) => {
                let world = world_matrix * self.xform;
                let render_items = || {
                    for item in items {
                        item.walk(
                            render_context,
                            scene_context,
                            &world,
                            projection_matrix,
                            view_matrix,
                            current_material,
                            queue,
                        )
                    }
                };
                match node {
                    // Shadows and translucent subtrees (the transparent pass
                    // draws them) aren't portal-culled: a hidden room still casts.
                    CellsNode::Walk(cells) => {
                        let visible = if depth_pass
                            || render_context.opacity_stage == crate::OpacityStage::Draw
                        {
                            None
                        } else {
                            scene_context.walk_cells(cells, projection_matrix, view_matrix, &world)
                        };
                        let outer = scene_context.portal_visible.replace(visible);
                        render_items();
                        scene_context.portal_visible.replace(outer);
                    }
                    // An empty list is in no cell: always drawn, like an unmarked node.
                    CellsNode::In(ids) => {
                        let hide = !scene_context.portal_hidden.get()
                            && !ids.is_empty()
                            && scene_context.portal_visible.borrow().as_ref().is_some_and(
                                |visible| {
                                    !ids.iter().any(|&id| {
                                        visible.get(id as usize).copied().unwrap_or(true)
                                    })
                                },
                            );
                        if hide {
                            crate::gpu_counters::gpu_counters().cells_hidden();
                            scene_context.portal_hidden.set(true);
                        }
                        render_items();
                        if hide {
                            scene_context.portal_hidden.set(false);
                        }
                    }
                }
            }
            // `Scene.keepResident`: walked as a hidden cell is, so every leaf
            // keeps its GPU resources and draws nothing, in every pass.
            SceneObject::Resident(items) => {
                let world = world_matrix * self.xform;
                let hidden = scene_context.portal_hidden.replace(true);
                let resident = scene_context.resident_only.replace(true);
                for item in items {
                    item.walk(
                        render_context,
                        scene_context,
                        &world,
                        projection_matrix,
                        view_matrix,
                        current_material,
                        queue,
                    )
                }
                scene_context.portal_hidden.set(hidden);
                scene_context.resident_only.set(resident);
            }
            // `Scene.castShadows`: a group that sets, for its subtree, whether
            // the depth pass draws it.
            SceneObject::CastShadows(casts, items) => {
                let world = world_matrix * self.xform;
                let outer = render_context
                    .shadow_casters
                    .then(|| render_context.shadow_off.replace(!casts));
                for item in items {
                    item.walk(
                        render_context,
                        scene_context,
                        &world,
                        projection_matrix,
                        view_matrix,
                        current_material,
                        queue,
                    )
                }
                if let Some(outer) = outer {
                    render_context.shadow_off.set(outer);
                }
            }
            // `Scene.daylight`: a group that sets the amount its lit leaves
            // upload.
            SceneObject::Daylight(amount, items) => {
                let world = world_matrix * self.xform;
                let outer = render_context.daylight.replace(*amount);
                for item in items {
                    item.walk(
                        render_context,
                        scene_context,
                        &world,
                        projection_matrix,
                        view_matrix,
                        current_material,
                        queue,
                    )
                }
                render_context.daylight.set(outer);
            }
            // `Scene.facing`: a group whose text turns to the camera.
            SceneObject::Facing(items) => {
                let world = world_matrix * self.xform;
                let outer = scene_context.text_state.get();
                scene_context.text_state.set(TextState { facing: true, ..outer });
                for item in items {
                    item.walk(
                        render_context,
                        scene_context,
                        &world,
                        projection_matrix,
                        view_matrix,
                        current_material,
                        queue,
                    )
                }
                scene_context.text_state.set(outer);
            }
            SceneObject::Instanced {
                template,
                instances,
                paints,
            } => {
                if instances.is_empty() {
                    return;
                }
                // Paints of another length (a hand-built or deserialized
                // frame; the prelude refuses them) are ignored, never read
                // past their end.
                let paints = paints.as_ref().filter(|p| p.len() == instances.len());
                let recognized = instancing::recognize(template);
                // A blend template draws in its blend pass, like the Material
                // arm: a hardware one is wholly blend; an expanded one draws
                // its opaque parts here and is queued for its blend parts.
                let hardware_blend = match &recognized {
                    Some(instancing::RecognizedTemplate::Primitive(primitive)) => {
                        primitive.material.blend_mode()
                    }
                    _ => None,
                };
                match render_context.blend_stage {
                    Some(stage) => {
                        let draws = match &recognized {
                            // Nested in a blend material, it takes that pass.
                            Some(instancing::RecognizedTemplate::Primitive(_))
                                if hardware_blend.is_some() =>
                            {
                                render_context.blend_inside.get() || hardware_blend == Some(stage)
                            }
                            Some(instancing::RecognizedTemplate::Model(model)) if has_layers(model.description) => {
                                render_context.blend_inside.get() || stage == BlendMode::Additive
                            }
                            Some(_) => render_context.blend_inside.get(),
                            None => true,
                        };
                        if !draws {
                            return;
                        }
                    }
                    None if !scene_context.portal_hidden.get() => {
                        if let Some(queue) = queue {
                            for mode in BLEND_MODES {
                                let has = match &recognized {
                                    Some(instancing::RecognizedTemplate::Model(model)) => {
                                        mode == BlendMode::Additive && has_layers(model.description)
                                    }
                                    Some(_) => hardware_blend == Some(mode),
                                    None => template.has_blend(mode),
                                };
                                if has {
                                    queue.push(self, world_matrix, mode, scene_context);
                                }
                            }
                        }
                        if hardware_blend.is_some() {
                            return;
                        }
                    }
                    None => {}
                }
                // A hardware template's own `Scene.castShadows` beats the
                // enclosing one; an expanded template renders its own.
                if render_context.shadow_casters
                    && recognized.as_ref().is_some_and(|recognized| {
                        !recognized
                            .casts_shadows()
                            .unwrap_or(!render_context.shadow_off.get())
                    })
                {
                    return;
                }
                let xform = world_matrix * self.xform;
                // A whole node culls when every copy's box is outside. The
                // extent acquires the list's buffer, so a culled list stays
                // resident. CPU-expanded templates cull per leaf instead.
                let culled = |renderer: &mut InstancedRenderer, template: Option<Aabb>| {
                    if scene_context.portal_hidden.get() {
                        renderer.instance_extent(render_context.gl, instances);
                        return true;
                    }
                    let Some(template) = template.filter(|t| !t.is_empty()) else {
                        return false;
                    };
                    if !scene_context.cull.get() {
                        return false;
                    }
                    let extent = renderer.instance_extent(render_context.gl, instances);
                    let reach = cgmath::vec3(1.0, 1.0, 1.0) * (template.radius() * extent.stretch);
                    let bounds = Aabb {
                        min: extent.positions.min - reach,
                        max: extent.positions.max + reach,
                    };
                    scene_context.culled(projection_matrix, view_matrix, &xform, &bounds)
                };
                match recognized {
                    Some(instancing::RecognizedTemplate::Primitive(recognized)) => {
                        let bounds = primitive_bounds(recognized.primitive)
                            .map(|bounds| bounds.transform(&recognized.local));
                        // A world-tiled lit texture: bound for the forward
                        // draw; a pixel texture stays resident when culled
                        // or hidden.
                        let texture = match recognized.material {
                            MaterialDescription::Lit {
                                texture: Some(texture),
                                ..
                            }
                            | MaterialDescription::Multiply {
                                texture: Some(texture),
                                ..
                            }
                            | MaterialDescription::Additive {
                                texture: Some(texture),
                                ..
                            } => Some(texture),
                            _ => None,
                        };
                        let mut renderer = scene_context.instanced_renderer(render_context);
                        // Before the cull, so a culled or hidden node's paints
                        // stay resident too. A model template ignores paints.
                        if let Some(paints) = paints {
                            renderer.paint_buffer(render_context.gl, paints);
                        }
                        if culled(&mut renderer, bounds) {
                            if let Some(texture) = texture {
                                scene_context.keep_texture(render_context.gl, texture, true);
                            }
                            return;
                        }
                        if let Some(texture) =
                            texture.filter(|_| render_context.render_pass != RenderPass::DepthOnly)
                        {
                            material_description::bind_texture_description(
                                texture,
                                0,
                                SpriteSampling::Linear,
                                true,
                                &scene_context.texture_pipeline,
                                render_context,
                                scene_context,
                            );
                        }
                        renderer.draw_primitive(
                            render_context,
                            &recognized,
                            instances,
                            paints,
                            &xform,
                            projection_matrix,
                            view_matrix,
                        );
                    }
                    Some(instancing::RecognizedTemplate::Model(recognized)) => {
                        let (hydrated_model, file, selected) = resolve_handle_for_draw(
                            render_context,
                            scene_context,
                            recognized.description,
                        );
                        // Resolving kept it resident; portal-hidden, skip the pose.
                        if scene_context.portal_hidden.get() {
                            scene_context.keep_model_texture(
                                render_context.gl,
                                &recognized.description.handle,
                            );
                            let mut renderer = scene_context.instanced_renderer(render_context);
                            renderer.instance_extent(render_context.gl, instances);
                            return;
                        }
                        let key = instanced_renderer::ModelKey::of(&recognized.description.handle);
                        // Whether the model is rigid or skinned is only
                        // knowable now. A SKINNED model instances at the
                        // SHARED pose: the stamp of a group of same-tts
                        // copies is exactly one sampled pose repeated, so
                        // the pose evaluates and uploads once and every
                        // copy skins from it. (Per-instance playheads are
                        // the next ladder rung.)
                        let is_skinned = hydrated_model.skeleton.get_joint_count() > 0;
                        let (joints, bounds) = if is_skinned {
                            cached_pose_joints(
                                render_context,
                                scene_context,
                                &hydrated_model,
                                recognized.description,
                                selected,
                                file,
                            )
                        } else {
                            let bounds = hydrated_model
                                .meshes
                                .iter()
                                .filter(|mesh| draws_mesh(recognized.description, selected, mesh))
                                .fold(Aabb::empty(), |acc, mesh| {
                                    acc.union(&mesh.bounds.local.transform(&mesh.transform))
                                });
                            (Arc::from([]), Some(bounds))
                        };
                        let bounds = bounds.map(|bounds| bounds.transform(&recognized.local));
                        let mut renderer = scene_context.instanced_renderer(render_context);
                        if culled(&mut renderer, bounds) {
                            return;
                        }
                        let draws = |mesh: &crate::model::ModelMesh| {
                            draws_mesh(recognized.description, selected, mesh) && draws_layer(render_context, mesh)
                        };
                        if is_skinned {
                            renderer.draw_skinned_model(
                                render_context,
                                &key,
                                &hydrated_model,
                                &draws,
                                &|mesh| {
                                    bind_model_base_color(
                                        mesh,
                                        render_context,
                                        scene_context,
                                    )
                                },
                                &joints,
                                &recognized.local,
                                instances,
                                &xform,
                                projection_matrix,
                                view_matrix,
                            );
                        } else {
                            renderer.draw_model(
                                render_context,
                                &key,
                                &hydrated_model,
                                &draws,
                                &recognized.local,
                                instances,
                                &xform,
                                projection_matrix,
                                view_matrix,
                            );
                        }
                    }
                    // The honest fallback: render the stamp-equivalent group
                    // (the semantics itself), with a once-per-topology perf
                    // note so the cost is visible. The note is emitted from
                    // the forward pass only and its message formats lazily —
                    // the steady-state cost is the key summary, which is
                    // O(template size) and dwarfed by the expansion itself.
                    None => {
                        if !depth_pass {
                            let summary = instancing::template_summary(template);
                            let copies = instances.len();
                            scene_context.warn_once_with(
                                &format!("instanced-fallback:{summary}"),
                                || {
                                    format!(
                                        "[functor] Scene.instanced template `{summary}` is not hardware-instanced \
— rendering {copies} copies as a stamped group, comparable to writing \
the group by hand (hardware templates are one cube/sphere/cylinder/quad/billboard/plane \
leaf under transforms and at most one solid Scene.color / Scene.lit / \
Scene.emissive, Scene.litWorldTexture or blend material, or a bare Scene.model \
leaf under transforms)"
                                    )
                                },
                            );
                        }
                        expand_instanced(template, instances, paints).render(
                            render_context,
                            scene_context,
                            &xform,
                            projection_matrix,
                            view_matrix,
                            current_material,
                        );
                    }
                }
            }

            SceneObject::Geometry(Shape::Cube) => {
                let xform = world_matrix * self.xform;
                if scene_context.culled(projection_matrix, view_matrix, &xform, &CUBE_BOUNDS) {
                    return;
                }
                geometry_material.draw_opaque(
                    &render_context,
                    &projection_matrix,
                    &view_matrix,
                    &xform,
                    &skinning_data,
                );
                scene_context.cube.borrow_mut().draw(&render_context.gl);
            }
            SceneObject::Geometry(Shape::Cylinder) => {
                let xform = world_matrix * self.xform;
                if scene_context.culled(projection_matrix, view_matrix, &xform, &CUBE_BOUNDS) {
                    return;
                }
                geometry_material.draw_opaque(
                    &render_context,
                    &projection_matrix,
                    &view_matrix,
                    &xform,
                    &skinning_data,
                );

                scene_context.cylinder.borrow_mut().draw(&render_context.gl);
            }
            SceneObject::Geometry(Shape::Sphere) => {
                let xform = world_matrix * self.xform;
                if scene_context.culled(projection_matrix, view_matrix, &xform, &SPHERE_BOUNDS) {
                    return;
                }
                geometry_material.draw_opaque(
                    &render_context,
                    &projection_matrix,
                    &view_matrix,
                    &xform,
                    &skinning_data,
                );

                scene_context.sphere.borrow_mut().draw(&render_context.gl);
            }
            SceneObject::Geometry(shape @ (Shape::Quad | Shape::Billboard)) => {
                let is_billboard = matches!(shape, Shape::Billboard);
                // Billboards cast no shadow (see `Shape::Billboard`): skip
                // them in the depth pass, matching the instanced hardware
                // path's skip.
                if !(is_billboard && depth_pass) {
                    let acc = world_matrix * self.xform;
                    // Billboards turn to face each pass's camera: always drawn.
                    if !is_billboard
                        && scene_context.culled(projection_matrix, view_matrix, &acc, &QUAD_BOUNDS)
                    {
                        return;
                    }
                    let xform = if is_billboard {
                        billboard_xform(&acc, view_matrix)
                    } else {
                        acc
                    };
                    geometry_material.draw_opaque(
                        &render_context,
                        &projection_matrix,
                        &view_matrix,
                        &xform,
                        &skinning_data,
                    );
                    scene_context.quad.borrow_mut().draw(&render_context.gl);
                }
            }
            SceneObject::Geometry(Shape::Plane) => {
                let xform = world_matrix * self.xform;
                if scene_context.culled(projection_matrix, view_matrix, &xform, &PLANE_BOUNDS) {
                    return;
                }
                geometry_material.draw_opaque(
                    &render_context,
                    &projection_matrix,
                    &view_matrix,
                    &xform,
                    &skinning_data,
                );
                scene_context.plane.borrow_mut().draw(&render_context.gl);
            }
            SceneObject::Geometry(Shape::Heightmap {
                rows,
                cols,
                heights,
            }) => {
                let xform = world_matrix * self.xform;
                geometry_material.draw_opaque(
                    &render_context,
                    &projection_matrix,
                    &view_matrix,
                    &xform,
                    &skinning_data,
                );
                // One persistent GL mesh per (rows, cols): build it on first sight,
                // then re-upload its vertices in place only when the heights change
                // (a no-op for static terrain). No per-frame VAO/VBO/EBO churn.
                let mut heightmaps = scene_context.heightmaps.borrow_mut();
                let counters = crate::gpu_counters::gpu_counters();
                let mesh = match heightmaps.entry((*rows, *cols)) {
                    std::collections::hash_map::Entry::Occupied(e) => {
                        counters.cache_hit();
                        e.into_mut()
                    }
                    std::collections::hash_map::Entry::Vacant(e) => {
                        counters.cache_miss();
                        e.insert(geometry::HeightmapMesh::create(
                            &render_context.gl,
                            *rows as usize,
                            *cols as usize,
                            heights,
                        ))
                    }
                };
                mesh.update(&render_context.gl, heights);
                mesh.draw(&render_context.gl);
            }
            // Queued for the pass's text batch, which draws after the blend
            // passes: no shadow. Inside a blend material it is queued once,
            // by that material's own pass. Culled at its placement in this
            // pass, so a facing label tests the box it draws.
            SceneObject::Geometry(Shape::Text { text, layout }) => {
                if depth_pass {
                    return;
                }
                let acc = world_matrix * self.xform;
                let state = scene_context.text_state.get();
                let xform = if state.facing { facing_xform(&acc, view_matrix) } else { acc };
                let laid = text_layout::layout(text, *layout);
                if scene_context.culled(projection_matrix, view_matrix, &xform, &laid.bounds) {
                    return;
                }
                let color = crate::color_space::srgb_to_linear_vec4(state.color);
                scene_context.texts.borrow_mut().push(TextDraw {
                    quads: laid.quads,
                    xform,
                    color: color.into(),
                });
            }
            SceneObject::Geometry(Shape::Mesh { mesh }) => {
                let xform = world_matrix * self.xform;
                let gl = &render_context.gl;
                let counters = crate::gpu_counters::gpu_counters();
                let frame = scene_context.current_frame.get();
                let mut meshes = scene_context.meshes.borrow_mut();
                // Uploaded (and its bounds computed) on first sight, even
                // when culled; marked used either way, so it stays resident.
                let entry = match meshes.entry(Arc::as_ptr(mesh) as usize) {
                    std::collections::hash_map::Entry::Occupied(e) => {
                        counters.cache_hit();
                        e.into_mut()
                    }
                    std::collections::hash_map::Entry::Vacant(e) => {
                        counters.cache_miss();
                        let mut bounds = Aabb::empty();
                        for p in &mesh.positions {
                            bounds.extend((*p).into());
                        }
                        e.insert(RetainedMesh {
                            _source: mesh.clone(),
                            gpu: geometry::TriangleMesh::create(gl, mesh),
                            bounds,
                            used: Used::at(frame),
                        })
                    }
                };
                entry.used.mark(frame);
                if scene_context.culled(projection_matrix, view_matrix, &xform, &entry.bounds) {
                    return;
                }
                geometry_material.draw_opaque(
                    &render_context,
                    &projection_matrix,
                    &view_matrix,
                    &xform,
                    &skinning_data,
                );
                entry.gpu.draw(gl);
            }
            SceneObject::Geometry(Shape::ConvexPolygon { points }) => {
                // A polygon needs at least a triangle; anything less is rejected
                // at construction, so a shorter list here means malformed
                // protocol data and is skipped rather than drawn as garbage.
                if points.len() < 3 {
                    return;
                }
                let xform = world_matrix * self.xform;
                geometry_material.draw_opaque(
                    &render_context,
                    &projection_matrix,
                    &view_matrix,
                    &xform,
                    &skinning_data,
                );
                // One persistent mesh per point count (see `PolygonMesh`).
                let mut polygons = scene_context.polygons.borrow_mut();
                let counters = crate::gpu_counters::gpu_counters();
                let mesh = match polygons.entry(points.len()) {
                    std::collections::hash_map::Entry::Occupied(e) => {
                        counters.cache_hit();
                        e.into_mut()
                    }
                    std::collections::hash_map::Entry::Vacant(e) => {
                        counters.cache_miss();
                        e.insert(geometry::PolygonMesh::create(&render_context.gl, points))
                    }
                };
                mesh.update(&render_context.gl, points);
                mesh.draw(&render_context.gl);
            }
            SceneObject::Shared(_) => unreachable!("resolved"),
        }
    }
}

/// A `Shared` object serializes as the object it holds: no wire variant.
fn serialize_resolved<S>(obj: &Arc<SceneObject>, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    obj.resolved().serialize(serializer)
}

fn serialize_matrix<S>(matrix: &Matrix4<f32>, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    let array: [[f32; 4]; 4] = [
        [matrix.x[0], matrix.x[1], matrix.x[2], matrix.x[3]],
        [matrix.y[0], matrix.y[1], matrix.y[2], matrix.y[3]],
        [matrix.z[0], matrix.z[1], matrix.z[2], matrix.z[3]],
        [matrix.w[0], matrix.w[1], matrix.w[2], matrix.w[3]],
    ];
    array.serialize(serializer)
}

fn deserialize_matrix<'de, D>(deserializer: D) -> Result<Matrix4<f32>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let array = <[[f32; 4]; 4]>::deserialize(deserializer)?;
    Ok(Matrix4::new(
        array[0][0],
        array[0][1],
        array[0][2],
        array[0][3],
        array[1][0],
        array[1][1],
        array[1][2],
        array[1][3],
        array[2][0],
        array[2][1],
        array[2][2],
        array[2][3],
        array[3][0],
        array[3][1],
        array[3][2],
        array[3][3],
    ))
}

#[cfg(test)]
mod preload_tests {
    use super::*;
    use crate::asset::preload::{PreloadCommand, PreloadKind};
    use crate::asset::AssetCache;

    fn temp_glb(name: &str) -> String {
        // A minimal valid-magic glb (the model pipeline falls back panic-free
        // on truncated content — decode result doesn't matter here, only that
        // the byte-load SETTLES).
        let path = std::env::temp_dir().join(format!(
            "functor-preload-test-{}-{}",
            std::process::id(),
            name
        ));
        std::fs::write(&path, b"glTF").unwrap();
        path.to_string_lossy().to_string()
    }

    /// The driver loads queued commands through the pipelines, drives them
    /// to settlement (local reads settle on the first poll), reports settled
    /// preloadThen tokens exactly once, and counts the loads in the cache's
    /// progress (so `Sub.assets` sees preloads like any other load).
    #[test]
    fn drive_preloads_loads_settles_and_reports_tokens() {
        let ctx = SceneContext::new();
        let cache = Arc::new(AssetCache::new());
        let model = temp_glb("boss");
        let texture = temp_glb("wood");
        let missing = "preload/does-not-exist.glb".to_string();

        let settled = ctx.drive_preloads(
            &cache,
            vec![
                PreloadCommand {
                    kind: PreloadKind::Model,
                    locator: model.clone(),
                    token: Some(7),
                },
                PreloadCommand {
                    kind: PreloadKind::Model,
                    locator: missing.clone(),
                    token: Some(8),
                },
                PreloadCommand {
                    kind: PreloadKind::Texture,
                    locator: texture.clone(),
                    token: None,
                },
            ],
        );
        // Local reads settle on the first poll: the loaded model AND the
        // failed one both report (settled = loaded OR failed); the tokenless
        // texture settles silently.
        let mut sorted = settled.clone();
        sorted.sort();
        assert_eq!(sorted, vec![7, 8]);
        assert_eq!(ctx.preloads_in_flight(), 0, "nothing left in flight");

        // Preloads count in Sub.assets' snapshot like any load: 3 started,
        // 1 failed (progress keys by PATH, so distinct files are used).
        let progress = cache.progress();
        assert_eq!(progress.total, 3);
        assert_eq!(progress.failed.len(), 1);
        assert_eq!(progress.failed[0].0, missing);

        // A later frame with no commands is a cheap no-op.
        assert!(ctx.drive_preloads(&cache, vec![]).is_empty());

        for f in [model, texture] {
            let _ = std::fs::remove_file(&f);
        }
    }

    /// Whatever asked for it, a load requested once (drawn for one frame) and
    /// never again settles, from frames that don't use it.
    #[test]
    fn a_load_nothing_draws_any_more_settles() {
        let ctx = SceneContext::new();
        let cache = Arc::new(AssetCache::new());
        let paths: Vec<String> = (0..9).map(|n| temp_glb(&format!("unseen-{n}.png"))).collect();
        cache.load_asset_with_pipeline(ctx.model_pipeline.clone(), &paths[0]);
        cache.load_asset_with_pipeline(ctx.raw_image_pipeline.clone(), &paths[1]);
        cache.load_asset_with_pipeline(ctx.heightmap_pipeline.clone(), &paths[2]);
        for (pipeline, path) in [
            &ctx.texture_pipeline,
            &ctx.linear_texture_pipeline,
            &ctx.terrain_detail_pipeline,
            &ctx.terrain_colormap_pipeline,
            &ctx.terrain_normal_map_pipeline,
            &ctx.terrain_splat_pipeline,
        ]
        .into_iter()
        .zip(&paths[3..])
        {
            cache.load_asset_with_pipeline(pipeline.clone(), path);
        }
        assert_eq!((cache.progress().loaded, cache.progress().total), (0, 9));
        ctx.drive_preloads(&cache, vec![]);
        assert_eq!((cache.progress().loaded, cache.progress().total), (9, 9));
        for path in paths {
            let _ = std::fs::remove_file(path);
        }
    }

    /// Duplicate commands for one (kind, locator) MERGE into a single
    /// in-flight entry (no unbounded growth from spamming a stalled URL),
    /// and every waiting token still reports on settlement.
    #[test]
    fn duplicate_preloads_merge_and_report_every_token() {
        let ctx = SceneContext::new();
        let cache = Arc::new(AssetCache::new());
        // A remote url with no fetcher installed stays Loading? No — it
        // fails fast ("remote assets are not supported"); use a missing
        // local path scheduled twice IN ONE BATCH so the merge happens
        // before the first poll settles it.
        let missing = "preload/dup-missing.glb".to_string();
        let settled = ctx.drive_preloads(
            &cache,
            vec![
                PreloadCommand {
                    kind: PreloadKind::Model,
                    locator: missing.clone(),
                    token: Some(41),
                },
                PreloadCommand {
                    kind: PreloadKind::Model,
                    locator: missing.clone(),
                    token: Some(42),
                },
                // Restoring a whole-shell snapshot may resubmit a token to an
                // entry that is still alive in the driver. It stays one-shot.
                PreloadCommand {
                    kind: PreloadKind::Model,
                    locator: missing.clone(),
                    token: Some(42),
                },
                PreloadCommand {
                    kind: PreloadKind::Model,
                    locator: missing.clone(),
                    token: None,
                },
            ],
        );
        // One merged entry, settled on the first poll (missing file fails
        // fast), BOTH tokens delivered.
        let mut sorted = settled.clone();
        sorted.sort();
        assert_eq!(sorted, vec![41, 42]);
        assert_eq!(ctx.preloads_in_flight(), 0);
        // The path counted once in progress despite repeated commands.
        assert_eq!(cache.progress().total, 1);
    }

    #[test]
    fn terrain_request_snapshot_restore_discards_future_requests() {
        let ctx = SceneContext::new();
        let earlier = crate::terrain::TerrainSource {
            locator: "terrain/earlier.png".to_string(),
            while_pending: Vec::new(),
        };
        let future = crate::terrain::TerrainSource {
            locator: "terrain/future.png".to_string(),
            while_pending: Vec::new(),
        };

        crate::terrain::request_heightmap(earlier.clone());
        ctx.capture_terrain_requests();
        let snapshot = ctx.snapshot_terrain_requests();

        crate::terrain::request_heightmap(future);
        ctx.capture_terrain_requests();
        assert_eq!(ctx.snapshot_terrain_requests().len(), 2);

        ctx.restore_terrain_requests(snapshot);
        assert_eq!(ctx.snapshot_terrain_requests(), vec![earlier]);
    }

    #[test]
    fn terrain_decode_residency_evicts_sources_after_one_unused_epoch() {
        let mut residency = TerrainDecodeResidency::default();
        let mut evicted = Vec::new();

        residency.begin_epoch();
        residency.mark(["world-a.png", "proxy-a.png"]);
        residency.evict_stale(|locator| evicted.push(locator.to_string()));
        assert!(evicted.is_empty());

        residency.begin_epoch();
        residency.mark(["world-b.png"]);
        residency.evict_stale(|locator| evicted.push(locator.to_string()));
        assert!(evicted.is_empty(), "one unused epoch is retained as grace");

        residency.begin_epoch();
        residency.mark(["world-b.png"]);
        residency.evict_stale(|locator| evicted.push(locator.to_string()));
        evicted.sort();
        assert_eq!(evicted, ["proxy-a.png", "world-a.png"]);
    }

    #[test]
    fn settled_terrain_stand_ins_expire_while_the_primary_stays_resident() {
        let mut residency = TerrainDecodeResidency::default();
        let pending = vec!["world-low.png".to_string()];
        let mut evicted = Vec::new();

        residency.begin_epoch();
        residency.mark_source("world.png", &pending, true, |_| false);
        residency.evict_stale(|locator| evicted.push(locator.to_string()));

        residency.begin_epoch();
        residency.mark_source("world.png", &pending, false, |_| false);
        residency.evict_stale(|locator| evicted.push(locator.to_string()));
        assert!(evicted.is_empty(), "stand-in keeps one epoch of grace");

        residency.begin_epoch();
        residency.mark_source("world.png", &pending, false, |_| false);
        residency.evict_stale(|locator| evicted.push(locator.to_string()));
        assert_eq!(evicted, ["world-low.png"]);
        assert!(residency.used.contains_key("world.png"));
    }

    #[test]
    fn synchronously_reloaded_terrain_stand_in_remains_evictable() {
        let ctx = SceneContext::new();
        let cache = Arc::new(AssetCache::new());
        let primary = temp_glb("terrain-residency-primary.png");
        let stand_in = temp_glb("terrain-residency-stand-in.png");
        let pending = vec![stand_in.clone()];
        let primary_handle =
            cache.load_asset_with_pipeline(ctx.heightmap_pipeline.clone(), &primary);
        assert!(matches!(
            primary_handle.poll_state(),
            AssetPollState::Loaded(_)
        ));
        let stand_in_handle =
            cache.load_asset_with_pipeline(ctx.heightmap_pipeline.clone(), &stand_in);
        assert!(matches!(
            stand_in_handle.poll_state(),
            AssetPollState::Loaded(_)
        ));

        // Let the original settled stand-in age out of decoded residency.
        {
            let mut residency = ctx.terrain_decode_residency.borrow_mut();
            residency.begin_epoch();
            residency.mark([primary.as_str(), stand_in.as_str()]);
            residency.evict_stale(|locator| ctx.heightmap_pipeline.evict(locator));
            residency.begin_epoch();
            residency.mark([primary.as_str()]);
            residency.evict_stale(|locator| ctx.heightmap_pipeline.evict(locator));
            residency.begin_epoch();
            residency.mark([primary.as_str()]);
            residency.evict_stale(|locator| ctx.heightmap_pipeline.evict(locator));
        }
        assert!(ctx.heightmap_pipeline.get_opt(&stand_in).is_none());

        // Hot reload makes the already-started stand-in unsettled. Its local
        // read then settles synchronously during resolution while the primary
        // remains loaded.
        cache.evict(&stand_in);
        ctx.heightmap_pipeline.evict(&stand_in);
        assert!(cache.is_unsettled(&stand_in));
        {
            let mut residency = ctx.terrain_decode_residency.borrow_mut();
            residency.mark_unsettled(&pending, |locator| cache.is_unsettled(locator));
        }
        assert!(matches!(
            crate::asset::resolve_while_pending_state(
                &cache,
                &ctx.heightmap_pipeline,
                &primary_handle,
                &pending,
            ),
            crate::asset::WhilePendingState::Loaded(_)
        ));
        assert!(!cache.is_unsettled(&stand_in));
        ctx.terrain_decode_residency.borrow_mut().mark_source(
            &primary,
            &pending,
            false,
            |locator| cache.is_unsettled(locator),
        );
        assert!(
            ctx.terrain_decode_residency
                .borrow()
                .used
                .contains_key(&stand_in),
            "the pre-poll mark retains a synchronously settled decode"
        );

        // The refreshed decode still receives one grace epoch, then expires.
        {
            let mut residency = ctx.terrain_decode_residency.borrow_mut();
            residency.begin_epoch();
            residency.mark([primary.as_str()]);
            residency.evict_stale(|locator| ctx.heightmap_pipeline.evict(locator));
            assert!(ctx.heightmap_pipeline.get_opt(&stand_in).is_some());
            residency.begin_epoch();
            residency.mark([primary.as_str()]);
            residency.evict_stale(|locator| ctx.heightmap_pipeline.evict(locator));
        }
        assert!(ctx.heightmap_pipeline.get_opt(&stand_in).is_none());

        for path in [primary, stand_in] {
            let _ = std::fs::remove_file(path);
        }
    }

    /// A game that only ever declares `Physics.heightfield` — never a terrain
    /// in its scene — still hydrates collision: the physics declaration is
    /// what requests the heightmap, and the shell's terrain asset driver
    /// decodes and publishes it with no renderer in the loop. (Ported from
    /// the deleted netsim suite, which drove the same slice through a game
    /// instance; the fetch → decode → publish → heightfield chain here needs
    /// neither a producer nor a network.)
    #[test]
    fn physics_only_terrain_hydrates_without_a_renderer() {
        use crate::physics::{
            remove_world, with_world, Body, PhysicsScene, Shape, SteppedPhysics, DEFAULT_WORLD,
            FIXED_DT,
        };
        use crate::terrain::{TerrainGeometry, TerrainSource};

        remove_world(DEFAULT_WORLD);
        let path = std::env::temp_dir().join(format!(
            "functor-physics-only-terrain-{}.png",
            std::process::id()
        ));
        image::ImageBuffer::from_pixel(2, 2, image::Luma([u16::MAX]))
            .save(&path)
            .unwrap();
        let source = TerrainSource {
            locator: path.to_string_lossy().to_string(),
            while_pending: Vec::new(),
        };
        let scene = PhysicsScene::create(
            [0.0, -9.81, 0.0],
            vec![Body::fixed(
                "terrain".to_string(),
                Shape::Heightfield {
                    geometry: TerrainGeometry {
                        source: source.clone(),
                        width: 20.0,
                        depth: 20.0,
                        min_height: 0.0,
                        max_height: 10.0,
                    },
                    data: None,
                },
            )],
        );
        let hit_y = || {
            with_world(DEFAULT_WORLD, |world| {
                world
                    .raycast([0.0, 20.0, 0.0], [0.0, -1.0, 0.0], 30.0)
                    .map(|hit| hit.position[1])
            })
            .flatten()
        };

        let ctx = SceneContext::new();
        let cache = Arc::new(AssetCache::new());
        let mut physics = SteppedPhysics::new();

        // The first fixed frame declares the heightfield with no samples yet;
        // that declaration is the only thing that asks for the heightmap.
        physics.advance(&scene, FIXED_DT);
        assert!(hit_y().is_none(), "nothing to collide with before the load");

        // The shell's asset driver claims that request, decodes the file and
        // publishes it into the render/physics hydration bridge.
        ctx.drive_preloads(&cache, vec![]);
        assert!(
            crate::terrain::hydrated_heightmap(&source).is_some(),
            "the terrain driver published the decoded surface"
        );

        // The next frame builds the collider from the published samples.
        physics.advance(&scene, FIXED_DT);
        let hit = hit_y().expect("the hydrated heightfield collides");
        assert!(
            (hit - 10.0).abs() < 0.001,
            "the max-height sample reached physics: {hit}"
        );

        remove_world(DEFAULT_WORLD);
        let _ = std::fs::remove_file(&path);
    }
}

#[cfg(test)]
mod blend_tests {
    use super::*;

    fn with(material: MaterialDescription, child: Scene3D) -> Scene3D {
        Scene3D {
            obj: SceneObject::Material(material, vec![child]),
            xform: Matrix4::identity(),
        }
    }

    fn additive() -> MaterialDescription {
        MaterialDescription::Additive {
            color: cgmath::vec4(1.0, 1.0, 1.0, 1.0),
            fresnel: None,
            texture: None,
        }
    }

    fn multiply() -> MaterialDescription {
        MaterialDescription::Multiply {
            color: cgmath::vec4(1.0, 1.0, 1.0, 1.0),
            texture: None,
        }
    }

    /// An expanded template queues one draw per blend mode it holds, found
    /// through groups, nested templates and shared (memo) nodes, but not
    /// under `Scene.opacity`.
    #[test]
    fn blend_modes_are_found_anywhere_in_a_subtree() {
        let collect = |scene: &Scene3D| {
            BLEND_MODES.into_iter().filter(|&mode| scene.has_blend(mode)).collect::<Vec<_>>()
        };
        assert!(collect(&with(MaterialDescription::color(1.0, 1.0, 1.0, 1.0), Scene3D::cube())).is_empty());
        let translucent = Scene3D {
            obj: SceneObject::Opacity(0.5, vec![with(additive(), Scene3D::quad())]),
            xform: Matrix4::identity(),
        };
        assert!(collect(&translucent).is_empty());
        let pane = with(multiply(), Scene3D::quad());
        let shared = Scene3D {
            obj: SceneObject::Shared(Arc::new(with(additive(), Scene3D::quad()).obj)),
            xform: Matrix4::identity(),
        };
        let template = Scene3D {
            obj: SceneObject::Group(vec![Scene3D::cube(), shared, pane]),
            xform: Matrix4::identity(),
        };
        let instanced = Scene3D::instanced(template, vec![InstanceData::at([0.0, 0.0, 0.0])]);
        // Multiply first, whatever the scene order.
        assert_eq!(collect(&instanced), vec![BlendMode::Multiply, BlendMode::Additive]);
    }

    /// Blend materials never blend by alpha: the Tier A translucent-material
    /// path must stand down for them.
    #[test]
    fn blend_materials_have_no_color_alpha() {
        assert_eq!(multiply().color_alpha(), None);
        assert_eq!(additive().color_alpha(), None);
        assert_eq!(multiply().blend_mode(), Some(BlendMode::Multiply));
        assert_eq!(additive().blend_mode(), Some(BlendMode::Additive));
        assert_eq!(MaterialDescription::color(1.0, 1.0, 1.0, 1.0).blend_mode(), None);
    }
}

#[cfg(test)]
mod opacity_tests {
    use super::*;
    use cgmath::vec3;

    fn cube_at(x: f32) -> Scene3D {
        Scene3D {
            obj: SceneObject::Geometry(Shape::Cube),
            xform: Matrix4::from_translation(vec3(x, 0.0, 0.0)),
        }
    }

    fn cube_at_z(z: f32) -> Scene3D {
        Scene3D {
            obj: SceneObject::Geometry(Shape::Cube),
            xform: Matrix4::from_translation(vec3(0.0, 0.0, z)),
        }
    }

    fn opacity(alpha: f32, child: Scene3D) -> Scene3D {
        Scene3D {
            obj: SceneObject::Opacity(alpha, vec![child]),
            xform: Matrix4::identity(),
        }
    }

    fn group(items: Vec<Scene3D>) -> Scene3D {
        Scene3D {
            obj: SceneObject::Group(items),
            xform: Matrix4::identity(),
        }
    }

    #[test]
    fn a_scene_without_opacity_reports_none() {
        let scene = group(vec![
            cube_at(0.0),
            Scene3D {
                obj: SceneObject::Material(
                    MaterialDescription::color(1.0, 0.0, 0.0, 1.0),
                    vec![cube_at(1.0)],
                ),
                xform: Matrix4::identity(),
            },
        ]);
        assert!(!scene.has_opacity());

        let mut draws = Vec::new();
        scene.collect_transparent(&Matrix4::identity(), None, &mut draws);
        assert!(draws.is_empty());
    }

    #[test]
    fn deferred_text_keeps_an_outer_colour_through_a_texture() {
        let material = |m: MaterialDescription, child: Scene3D| Scene3D {
            obj: SceneObject::Material(m, vec![child]),
            xform: Matrix4::identity(),
        };
        let text = Scene3D::text("a", text_layout::TextLayout::LABEL);
        let textured = MaterialDescription::Texture(TextureDescription::File("t.png".into()));
        let scene = material(
            MaterialDescription::color(1.0, 0.0, 0.0, 1.0),
            material(textured, opacity(0.5, text)),
        );
        let mut draws = Vec::new();
        scene.collect_transparent(&Matrix4::identity(), None, &mut draws);
        assert_eq!(draws[0].text.color, cgmath::vec4(1.0, 0.0, 0.0, 1.0));
    }

    #[test]
    fn opacity_is_found_through_groups_and_materials() {
        let scene = group(vec![Scene3D {
            obj: SceneObject::Material(
                MaterialDescription::color(0.0, 1.0, 0.0, 1.0),
                vec![opacity(0.5, cube_at(0.0))],
            ),
            xform: Matrix4::identity(),
        }]);
        assert!(scene.has_opacity());
    }

    #[test]
    fn collect_takes_the_outermost_node_and_carries_its_material_and_parent_matrix() {
        let material = MaterialDescription::color(0.25, 0.5, 0.75, 1.0);
        // A translate ABOVE the opacity node — as a Group, which is the shape
        // the prelude builds for every transform — and a nested opacity below.
        let scene = Scene3D {
            obj: SceneObject::Group(vec![Scene3D {
                obj: SceneObject::Material(
                    material.clone(),
                    vec![opacity(0.5, opacity(0.5, cube_at(0.0)))],
                ),
                xform: Matrix4::identity(),
            }]),
            xform: Matrix4::from_translation(vec3(3.0, 0.0, 0.0)),
        };

        let mut draws = Vec::new();
        scene.collect_transparent(&Matrix4::identity(), None, &mut draws);

        assert_eq!(draws.len(), 1, "only the OUTERMOST opacity node is a draw");
        let draw = &draws[0];
        assert_eq!(draw.material, Some(&material));
        // The parent world matrix is everything accumulated ABOVE the node —
        // rendering the node re-applies its own xform, exactly like the opaque
        // walk does.
        assert_eq!(
            draw.parent_world,
            Matrix4::from_translation(vec3(3.0, 0.0, 0.0))
        );
        assert_eq!(draw.centroid, vec3(3.0, 0.0, 0.0));
    }

    #[test]
    fn sibling_opacity_nodes_are_separate_draws_with_their_own_centroids() {
        let scene = group(vec![
            opacity(0.5, cube_at(-4.0)),
            opacity(0.25, cube_at(6.0)),
        ]);

        let mut draws = Vec::new();
        scene.collect_transparent(&Matrix4::identity(), None, &mut draws);

        assert_eq!(draws.len(), 2);
        assert_eq!(draws[0].centroid, vec3(-4.0, 0.0, 0.0));
        assert_eq!(draws[1].centroid, vec3(6.0, 0.0, 0.0));
    }

    #[test]
    fn the_centroid_averages_the_subtree_leaf_origins() {
        // A translate INSIDE the opacity node still lands in the sort key —
        // this is why the key is a leaf average, not the node's own origin.
        let node = opacity(0.5, group(vec![cube_at(0.0), cube_at(10.0), cube_at(20.0)]));
        assert_eq!(
            node.leaf_centroid(&Matrix4::identity()),
            vec3(10.0, 0.0, 0.0)
        );
    }

    #[test]
    fn a_childless_opacity_node_falls_back_to_its_own_origin() {
        let node = Scene3D {
            obj: SceneObject::Opacity(0.5, vec![]),
            xform: Matrix4::from_translation(vec3(0.0, 7.0, 0.0)),
        };
        assert_eq!(
            node.leaf_centroid(&Matrix4::identity()),
            vec3(0.0, 7.0, 0.0)
        );
    }

    /// A camera at +Z looking back toward the origin (`look_at_rh`), matching
    /// how `Camera::view_matrix` builds one.
    fn view_from_z(z: f32) -> Matrix4<f32> {
        Matrix4::look_at_rh(
            cgmath::Point3::new(0.0, 0.0, z),
            cgmath::Point3::new(0.0, 0.0, 0.0),
            vec3(0.0, 1.0, 0.0),
        )
    }

    /// The sort is the whole correctness claim of the transparent pass, so it
    /// is tested WITHOUT a GL context: farthest first, whatever order the game
    /// declared them in.
    #[test]
    fn the_sort_puts_the_farthest_draw_first_regardless_of_declaration_order() {
        // Declared NEAREST-first, the wrong painter's order on purpose.
        let scene = group(vec![
            opacity(0.5, cube_at_z(4.0)),
            opacity(0.5, cube_at_z(-6.0)),
            opacity(0.5, cube_at_z(-1.0)),
        ]);
        let mut draws = Vec::new();
        scene.collect_transparent(&Matrix4::identity(), None, &mut draws);
        sort_back_to_front(&mut draws, &view_from_z(10.0));

        let order: Vec<f32> = draws.iter().map(|d| d.centroid.z).collect();
        assert_eq!(order, vec![-6.0, -1.0, 4.0], "farthest from the eye first");
    }

    /// Distance from the eye is NOT the key: a big off-axis node can be farther
    /// away than a node it overlaps on screen, which would reverse the blend
    /// exactly where it shows. View depth is what the depth test agrees with.
    #[test]
    fn the_sort_uses_view_depth_not_distance_from_the_eye() {
        let near_but_far_off_axis = Scene3D {
            obj: SceneObject::Opacity(0.5, vec![cube_at_z(0.0)]),
            xform: Matrix4::from_translation(vec3(40.0, 0.0, 0.0)),
        };
        let scene = group(vec![near_but_far_off_axis, opacity(0.5, cube_at_z(-5.0))]);
        let mut draws = Vec::new();
        scene.collect_transparent(&Matrix4::identity(), None, &mut draws);
        sort_back_to_front(&mut draws, &view_from_z(10.0));

        // By straight-line distance the off-axis node (~41 away) is FARTHER
        // than the on-axis one (15) and would sort first; by view depth it is
        // nearer, and draws last.
        assert_eq!(draws[0].centroid.z, -5.0);
        assert_eq!(draws[1].centroid.x, 40.0);
    }

    /// A non-finite centroid must not make the comparator intransitive —
    /// `sort_by` is allowed to PANIC on that, which would take the renderer
    /// down over one bad transform.
    #[test]
    fn a_non_finite_centroid_does_not_panic_the_sort() {
        let scene = group(vec![
            opacity(0.5, cube_at_z(1.0)),
            opacity(0.5, cube_at_z(f32::NAN)),
            opacity(0.5, cube_at_z(-3.0)),
        ]);
        let mut draws = Vec::new();
        scene.collect_transparent(&Matrix4::identity(), None, &mut draws);
        sort_back_to_front(&mut draws, &view_from_z(10.0));
        assert_eq!(draws.len(), 3);
    }

    /// A `Material` node's own `xform` is ignored by `Scene3D::render`, so the
    /// sort key must ignore it too — otherwise a translucent subtree sorts by a
    /// position nothing is ever drawn at.
    #[test]
    fn a_material_nodes_own_transform_is_ignored_like_the_renderer_ignores_it() {
        let scene = Scene3D {
            obj: SceneObject::Material(
                MaterialDescription::color(1.0, 1.0, 1.0, 1.0),
                vec![opacity(0.5, cube_at_z(0.0))],
            ),
            // Never applied by the renderer.
            xform: Matrix4::from_translation(vec3(100.0, 0.0, 0.0)),
        };
        let mut draws = Vec::new();
        scene.collect_transparent(&Matrix4::identity(), None, &mut draws);
        assert_eq!(draws[0].centroid, vec3(0.0, 0.0, 0.0));
        assert_eq!(draws[0].parent_world, Matrix4::identity());
    }

    /// `Shared` is invisible to `==` and serde: equal to its inline form,
    /// serialized as it, and a NaN inside is unequal even to the same `Arc`.
    #[test]
    fn shared_objects_compare_and_serialize_as_inline() {
        let inline = group(vec![cube_at(1.0), opacity(0.5, cube_at(2.0))]).obj;
        let shared = SceneObject::Shared(Arc::new(inline.clone()));
        assert!(shared == inline && inline == shared && shared == shared.clone());
        assert_eq!(
            serde_json::to_string(&shared).unwrap(),
            serde_json::to_string(&inline).unwrap()
        );
        let nan = SceneObject::Shared(Arc::new(opacity(f32::NAN, cube_at(0.0)).obj));
        assert!(nan != nan.clone());
    }

    #[test]
    fn animation_reaches_models_under_an_opacity_node() {
        let model = Scene3D::model(ModelDescription {
            handle: ModelHandle::File("Xbot.glb".to_string()),
            overrides: vec![],
            animation: None,
            while_pending: vec![],
            parts: Vec::new(),
        });
        let scene = opacity(0.5, model).with_animation(crate::anim::AnimExpr::Clip {
            name: "walk".to_string(),
            playhead: 0.0,
        });
        match &scene.obj {
            SceneObject::Opacity(_, items) => match &items[0].obj {
                SceneObject::Model(description) => {
                    assert!(
                        description.animation.is_some(),
                        "the pose reached the model"
                    )
                }
                other => panic!("expected the model, got {other:?}"),
            },
            other => panic!("expected the opacity node, got {other:?}"),
        }
    }

    #[test]
    fn opacity_participates_in_structural_equality_and_serialization() {
        let a = opacity(0.35, cube_at(0.0));
        let b = opacity(0.35, cube_at(0.0));
        let c = opacity(0.36, cube_at(0.0));
        assert_eq!(a, b, "Scene.equals sees equal alphas as equal");
        assert_ne!(a, c, "Scene.equals sees a different alpha as different");

        // The debug runtime's `GET /scene` and the golden path both read this.
        let json = serde_json::to_string(&a).expect("the scene serializes");
        assert!(
            json.contains("\"Opacity\""),
            "the node names itself: {json}"
        );
        assert!(json.contains("0.35"), "the alpha is on the wire: {json}");
        let round_tripped: Scene3D = serde_json::from_str(&json).expect("and deserializes");
        assert_eq!(round_tripped, a);
    }
}

#[cfg(test)]
mod pose_cache_tests {
    use super::*;
    use crate::anim::AnimExpr;

    fn model() -> Arc<Model> {
        Arc::new(Model {
            meshes: vec![],
            skeleton: crate::model::Skeleton::empty(),
            animations: vec![],
        })
    }

    fn clip(playhead: f32) -> Option<AnimExpr> {
        Some(AnimExpr::Clip {
            name: "walk".to_string(),
            playhead,
        })
    }

    #[test]
    fn a_cached_pose_matches_only_its_own_inputs() {
        let model = model();
        let cached = CachedPose {
            model: model.clone(),
            animation: clip(0.5),
            tts: 2.0,
            joints: Arc::from([]),
            parts: vec![vec!["Body".to_string()]],
            bounds: None,
        };
        assert!(cached.matches(&model, &clip(0.5), 2.0, &cached.parts));
        // A reused address with another model, expression or clock misses.
        assert!(!cached.matches(&self::model(), &clip(0.5), 2.0, &cached.parts));
        assert!(!cached.matches(&model, &clip(0.75), 2.0, &cached.parts));
        assert!(!cached.matches(&model, &None, 2.0, &cached.parts));
        assert!(!cached.matches(&model, &clip(0.5), 2.5, &cached.parts));
        assert!(!cached.matches(&model, &clip(0.5), 2.0, &[]), "another selection misses");
    }
}
