//! The hardware half of `Scene.instanced`: one `draw_elements_instanced` call
//! per recognized primitive template — or per mesh primitive of a recognized
//! rigid model template — in both the forward pass (unlit or lit, fogged,
//! tinted per instance) and the depth pass (so instances cast shadows exactly
//! like their stamped equivalent).
//!
//! Persistent GPU state is lazily created on first use — scenes that never
//! instance allocate nothing here. Per-primitive static meshes upload once;
//! instance records (52 bytes per copy) live in retained buffers keyed by the
//! node's instance list (see `instance_cache`), so an unchanged list uploads
//! once — not once per node per pass per frame.

use std::collections::HashMap;
use std::mem::{offset_of, size_of};

use cgmath::Matrix4;
use glow::HasContext;

use crate::fog::{FogUniforms, FOG_GLSL};
use crate::geometry::{
    cube_mesh_data, cylinder_mesh_data, plane_mesh_data, quad_mesh_data, sphere_mesh_data,
    MeshBufferHandles,
};
use crate::light::{lighting_glsl, LightingUniforms};
use crate::math::normal_matrix;
use crate::model::{GroupLayer, Model};
use crate::render::vertex::{BuiltInVertexChannel, Vertex, VertexAttributeType};
use crate::render::{VertexPositionTexture, VertexPositionTextureSkinned};
use crate::texture::RuntimeTexture;
use crate::shader::{Shader, ShaderType};
use crate::shader_program::{ShaderProgram, UniformLocation};
use crate::{DebugRenderMode, PerView, RenderContext, RenderPass};

use std::sync::Arc;

use super::instance_cache::{InstanceBufferCache, Records};
use super::instancing::{InstanceData, InstancedPrimitive, PaintData, RecognizedPrimitive};
use super::{InstanceList, MaterialDescription, PaintList};

// The instance transform is `translate * rotate * scale` applied on top of
// the template's internal `local` matrix, all under the node's accumulated
// `world`. Shared by every instanced vertex shader so all passes' instance
// placement is provably identical. `base` is the first instance-attribute
// location: 4 for the primitive/rigid-model shaders, 6 for the skinned ones
// (whose 4/5 carry the mesh's joint indices/weights).
//
// `billboardMode` (0/1) is the billboard template's draw-time seam: when 1,
// the copy's world-space center is kept and the vertex OFFSET around it is
// re-expressed on the camera axes (the transpose of the bound `view`'s upper
// 3×3 — its rows are camera right/up/back), so every copy faces the viewer
// while the instance rotation still spins it in the screen plane and the
// instance scale reads as screen-plane width/height. Only the forward pass
// billboards: billboarded copies are excluded from the depth pass entirely
// (billboards cast no shadow — a light-facing depth quad would make the
// camera-facing forward quad straddle its own shadow plane and self-shadow).
fn instance_transform_glsl(base: u32) -> String {
    format!(
        r#"
        layout (location = {p}) in vec3 instancePosition;
        layout (location = {r}) in vec4 instanceRotation;
        layout (location = {s}) in vec3 instanceScale;

        uniform mat4 world;
        uniform mat4 local;
        uniform mat4 view;
        uniform int billboardMode;

        vec3 rotate(vec4 q, vec3 v) {{
            return v + 2.0 * cross(q.xyz, cross(q.xyz, v) + q.w * v);
        }}

        vec3 instanceLocal(vec3 pos) {{
            vec4 lp = local * vec4(pos, 1.0);
            return rotate(instanceRotation, lp.xyz * instanceScale) + instancePosition;
        }}

        vec4 instanceWorld(vec3 pos) {{
            if (billboardMode == 1) {{
                // The offset is formed DIRECTLY (never as a difference of two
                // world-magnitude points, which would cancel catastrophically
                // for instances far from the origin).
                vec3 offset = mat3(world) * rotate(instanceRotation,
                    (mat3(local) * pos) * instanceScale);
                vec3 center = rotate(instanceRotation,
                    local[3].xyz * instanceScale) + instancePosition;
                vec4 wc = world * vec4(center, 1.0);
                return vec4(wc.xyz + transpose(mat3(view)) * offset, 1.0);
            }}
            return world * vec4(instanceLocal(pos), 1.0);
        }}
"#,
        p = base,
        r = base + 1,
        s = base + 2
    )
}

// A model mesh's vertex colour in the instanced VAOs, clear of both instance
// layouts (4-7 rigid, 6-9 skinned). Primitives pin it white.
const MODEL_COLOR_LOCATION: u32 = 10;

// `Scene.instancedPaint`'s stream (tint rgb, glow), a buffer of its own so a
// paint change never re-uploads the transforms. Without paints (and for
// model templates) the generic value is the identity paint.
const PAINT_LOCATION: u32 = 11;

// The joint blend shared by the skinned instanced vertex shaders — the same
// palette blend as `SkinnedMaterial` (200-joint uniform array), evaluated
// ONCE per node and read by every copy (the shared-pose contract).
const SKINNING_GLSL: &str = r#"
        #define MAX_JOINTS 200

        layout (location = 4) in vec4 inJointIndices;
        layout (location = 5) in vec4 inWeights;

        uniform mat4 jointTransforms[MAX_JOINTS];

        mat4 skinMatrix() {
            return inWeights.x * jointTransforms[int(inJointIndices.x)] +
                   inWeights.y * jointTransforms[int(inJointIndices.y)] +
                   inWeights.z * jointTransforms[int(inJointIndices.z)] +
                   inWeights.w * jointTransforms[int(inJointIndices.w)];
        }
"#;

// Normals are covectors: the inverse-transpose of `R * S` is `R * S⁻¹`, hence
// rotate(normal / instanceScale); the template-internal part uses the
// precomputed `localNormalMatrix`, and the enclosing `world` uses
// `normalMatrix`. Tangents are ordinary directions and keep the plain
// matrices. A zero (or denormal) scale axis clamps to 1 for the NORMAL only —
// the CPU path's `normal_matrix` likewise falls back on a singular matrix, so
// a flattened copy shades sanely instead of dividing to NaN.
const VERTEX_SHADER_SOURCE: &str = r#"
        layout (location = 0) in vec3 inPos;
        layout (location = 1) in vec2 inTex;
        layout (location = 2) in vec3 inNormal;
        layout (location = 3) in vec4 inTangent;
        layout (location = 7) in vec3 instanceTint;
        layout (location = 10) in vec4 inColor; // MODEL_COLOR_LOCATION
        layout (location = 11) in vec4 instancePaint; // PAINT_LOCATION: tint rgb, glow

        uniform vec4 baseColor; // raw sRGB-authored — see FRAGMENT_SHADER_SOURCE
        uniform mat3 normalMatrix;
        uniform mat3 localNormalMatrix;
        uniform mat4 projection;

        out vec2 texCoord;
        out vec3 worldPos;
        out vec3 worldNormal;
        out vec3 worldTangent;
        out vec4 instanceColor; // linear rgb + alpha
        out float instanceGlow;

        void main() {
            vec4 wp = instanceWorld(inPos);
            texCoord = inTex;
            worldPos = wp.xyz;
            instanceColor = vec4(functorSrgbToLinear(
                baseColor.rgb * instanceTint * instancePaint.rgb), baseColor.a) * inColor;
            instanceGlow = clamp(instancePaint.a, 0.0, 1.0);
            vec3 ln = localNormalMatrix * inNormal;
            vec3 safeScale = mix(instanceScale, vec3(1.0),
                vec3(lessThan(abs(instanceScale), vec3(1e-8))));
            vec3 wn = normalMatrix * rotate(instanceRotation, ln / safeScale);
            vec3 lt = mat3(local) * inTangent.xyz;
            vec3 wt = mat3(world) * rotate(instanceRotation, lt * instanceScale);
            // A billboarded copy's frame rotates with its offset: the same
            // inverse view rotation applies to normal and tangent, matching
            // the CPU-expanded reference (`billboard_xform`'s T * R_view⁻¹ * L
            // — R_view⁻¹ is orthonormal, so it is its own inverse-transpose).
            mat3 bb = billboardMode == 1 ? transpose(mat3(view)) : mat3(1.0);
            worldNormal = bb * wn;
            worldTangent = bb * wt;
            gl_Position = projection * view * wp;
        }
"#;

// Concatenated after `FOG_GLSL` + `lighting_glsl()` so the lit mode's light
// loop, shadow sampling, and uniforms match `LitMaterial` exactly.
//
// Color space: `baseColor` arrives RAW (sRGB-authored, NOT CPU-decoded like
// the plain materials'), because the per-instance tint attribute is also
// sRGB-authored and the CPU stamp multiplies tint into the material color
// BEFORE its uniform-boundary decode — so matching it exactly requires
// `srgbToLinear(base * tint)`, which only the shader can compute (per vertex:
// both factors are per-instance constants). Recognition
// guarantees the tint only meets a texture where the stamp multiplies it
// in too: a primitive template's texture is a world-tiled lit one (the stamp
// tints its color, then samples), and model templates (textured) pin the
// tint to white.
const FRAGMENT_SHADER_SOURCE: &str = r#"
        out vec4 fragColor;

        in vec2 texCoord;
        in highp vec3 worldPos; // full precision for the light loop (see lighting_glsl)
        in vec3 worldNormal;
        in vec3 worldTangent;
        in vec4 instanceColor;
        in float instanceGlow;

        uniform sampler2D texture1;
        uniform int useTexture;   // albedo on unit 0 (glTF base color, or a world-tiled lit texture)
        uniform highp float worldTile;  // > 0: box-map texture1 by world position (WORLD_TEXTURE_GLSL)
        uniform int materialMode; // 0 = unlit (color/emissive/model in an unlit frame), 1 = lit
        uniform int debugMode;    // 0 = authored, 1 = normals, 2 = tangents
        uniform float specularScale; // lit mode's highlight: 0 for rough static models
        // The template's Lit glow, composed with the paint's: always 0 from
        // Functor Lang (only stamped copies get one), but a wire frame may carry it.
        uniform float materialGlow;

        void main() {
            // Debug views store their raw value on every surface: decode, so
            // the epilogue / sRGB attachment encodes it back.
            if (debugMode == 1) {
                fragColor = functorOutput(
                    vec4(functorSrgbToLinear(normalize(worldNormal) * 0.5 + 0.5), 1.0));
            } else if (debugMode == 2) {
                fragColor = functorOutput(
                    vec4(functorSrgbToLinear(normalize(worldTangent) * 0.5 + 0.5), 1.0));
            } else {
                vec3 albedo = instanceColor.rgb;
                float alpha = instanceColor.a;
                if (useTexture == 1) {
                    // linear (sRGB storage)
                    vec4 texel = worldTile > 0.0
                        ? worldTexture(texture1, worldPos, normalize(worldNormal), worldTile)
                        : texture(texture1, texCoord);
                    albedo = albedo * texel.rgb;
                    alpha = alpha * texel.a;
                }
                vec3 shaded = albedo;
                if (materialMode == 1) {
                    vec3 n = normalize(worldNormal);
                    vec3 diffuseLight;
                    vec3 specularLight;
                    accumulateLights(n, worldPos, diffuseLight, specularLight);
                    shaded = albedo * diffuseLight + specularLight * specularScale;
                    // Two glows in turn (see `compose_glow`).
                    float glow = 1.0 - (1.0 - materialGlow) * (1.0 - instanceGlow);
                    shaded = mix(shaded, albedo, glow);
                }
                fragColor = functorOutput(vec4(applyFog(shaded, worldPos), alpha));
            }
        }
"#;

// Depth-pass twin: positions only (via the shared instance placement), packing
// depth with the same shared snippet as `DepthMaterial` so instanced copies
// land in the same RGBA8 shadow map.
const DEPTH_VERTEX_SHADER_SOURCE: &str = r#"
        layout (location = 0) in vec3 inPos;

        uniform mat4 projection;

        void main() {
            gl_Position = projection * view * world * vec4(instanceLocal(inPos), 1.0);
        }
"#;

const DEPTH_FRAGMENT_SHADER_SOURCE: &str = r#"
        out vec4 fragColor;

        void main() {
            fragColor = packDepth(gl_FragCoord.z);
        }
"#;

// Skinned instanced forward vertex shader: skin in mesh space (the skeleton
// carries the chain to the model root — glTF ignores a skinned mesh's node
// transform), then the shared instance placement. Outputs match
// `FRAGMENT_SHADER_SOURCE`, which draws textured here, lit unless the mesh is
// `unlit` (materialMode 1 or 0, useTexture 1) — the same shading as `SkinnedMaterial`'s stamped copies.
// Normals/tangents take the joint blend first (the `SkinnedMaterial`
// convention, which assumes rigid joint transforms), then the same
// per-stage inverse-transpose treatment as the primitive shader. The tint
// attribute sits at location 9, pinned to white for bare model templates.
const SKINNED_VERTEX_SHADER_SOURCE: &str = r#"
        layout (location = 0) in vec3 inPos;
        layout (location = 1) in vec2 inTex;
        layout (location = 2) in vec3 inNormal;
        layout (location = 3) in vec4 inTangent;
        layout (location = 9) in vec3 instanceTint;
        layout (location = 10) in vec4 inColor; // MODEL_COLOR_LOCATION

        uniform vec4 baseColor; // raw sRGB-authored — see FRAGMENT_SHADER_SOURCE
        uniform mat3 normalMatrix;
        uniform mat3 localNormalMatrix;
        uniform mat4 projection;

        out vec2 texCoord;
        out vec3 worldPos;
        out vec3 worldNormal;
        out vec3 worldTangent;
        out vec4 instanceColor; // linear rgb + alpha
        out float instanceGlow; // model templates take no paint

        void main() {
            instanceGlow = 0.0;
            mat4 skin = skinMatrix();
            vec3 sp = (skin * vec4(inPos, 1.0)).xyz;
            vec4 wp = world * vec4(instanceLocal(sp), 1.0);
            texCoord = inTex;
            worldPos = wp.xyz;
            instanceColor =
                vec4(functorSrgbToLinear(baseColor.rgb * instanceTint), baseColor.a) * inColor;
            vec3 ln = localNormalMatrix * (mat3(skin) * inNormal);
            vec3 safeScale = mix(instanceScale, vec3(1.0),
                vec3(lessThan(abs(instanceScale), vec3(1e-8))));
            worldNormal = normalMatrix * rotate(instanceRotation, ln / safeScale);
#ifdef UNIT_NORMALS
            worldNormal = normalize(worldNormal);
#endif
            vec3 lt = mat3(local) * (mat3(skin) * inTangent.xyz);
            worldTangent = mat3(world) * rotate(instanceRotation, lt * instanceScale);
            gl_Position = projection * view * wp;
        }
"#;

// Skinned depth-pass twin: skin, place, packDepth — so animated instanced
// copies cast a correctly deforming shadow (the `SkinnedDepthMaterial`
// contract).
const SKINNED_DEPTH_VERTEX_SHADER_SOURCE: &str = r#"
        layout (location = 0) in vec3 inPos;

        uniform mat4 projection;

        void main() {
            vec3 sp = (skinMatrix() * vec4(inPos, 1.0)).xyz;
            gl_Position = projection * view * world * vec4(instanceLocal(sp), 1.0);
        }
"#;

struct ForwardUniforms {
    world: UniformLocation,
    local: UniformLocation,
    normal_matrix: UniformLocation,
    local_normal_matrix: UniformLocation,
    view: UniformLocation,
    projection: UniformLocation,
    base_color: UniformLocation,
    texture1: UniformLocation,
    use_texture: UniformLocation,
    world_tile: UniformLocation,
    material_mode: UniformLocation,
    debug_mode: UniformLocation,
    specular_scale: UniformLocation,
    material_glow: UniformLocation,
    // The skinned vertex shader never billboards, so its program compiles
    // `billboardMode` out and has no location for it.
    billboard_mode: Option<UniformLocation>,
    lighting: LightingUniforms,
    fog: FogUniforms,
    output: crate::color_space::OutputEncodeUniform,
}

struct DepthUniforms {
    world: UniformLocation,
    local: UniformLocation,
    view: UniformLocation,
    projection: UniformLocation,
}

/// One primitive's persistent static mesh. Its VAO's instance attributes are
/// pointed at the drawn node's retained instance buffer at each draw.
struct MeshBuffers {
    vao: glow::VertexArray,
    _vertex_buffer: glow::Buffer,
    index_buffer: glow::Buffer,
    index_count: i32,
}

/// One model's instanced GPU state: a VAO per mesh primitive over the mesh's
/// own vertex/index buffers (instance attributes pointed per draw).
struct ModelInstancedState {
    meshes: Vec<ModelMeshVao>,
}

struct ModelMeshVao {
    vao: glow::VertexArray,
    /// The mesh's own VBO the VAO reads vertices from — compared against the
    /// live handle each draw to detect a stale entry after an asset
    /// evict/hot-reload replaced the model's GL buffers.
    vertex_buffer: glow::Buffer,
}

/// The skinned program pair (forward + depth) with their uniform sets and
/// palette locations — built lazily on the FIRST skinned instanced draw, so
/// a scene that only instances primitives or rigid models never pays their
/// compile/link.
struct SkinnedPrograms {
    forward: ShaderProgram,
    forward_uniforms: ForwardUniforms,
    forward_joints: UniformLocation,
    depth: ShaderProgram,
    depth_uniforms: DepthUniforms,
    depth_joints: UniformLocation,
}

impl SkinnedPrograms {
    fn new(gl: &glow::Context, shader_version: &str) -> Self {
        let forward = build_program(
            gl,
            shader_version,
            &format!(
                "{}\n{}\n{}",
                instance_transform_glsl(6),
                SKINNING_GLSL,
                SKINNED_VERTEX_SHADER_SOURCE
            ),
            &forward_fragment_source(),
        );
        let forward_uniforms = forward_uniforms_of(&forward, gl);
        let forward_joints = forward.get_uniform_location(gl, "jointTransforms");

        let depth = build_program(
            gl,
            shader_version,
            &format!(
                "{}\n{}\n{}",
                instance_transform_glsl(6),
                SKINNING_GLSL,
                SKINNED_DEPTH_VERTEX_SHADER_SOURCE
            ),
            &depth_fragment_source(),
        );
        let depth_uniforms = depth_uniforms_of(&depth, gl);
        let depth_joints = depth.get_uniform_location(gl, "jointTransforms");

        Self {
            forward,
            forward_uniforms,
            forward_joints,
            depth,
            depth_uniforms,
            depth_joints,
        }
    }
}

// `Scene.reflection` (additive, fresnel) on the primitive vertex shader:
// the instance's tinted color times the reflected sky. Fog fades it toward
// the additive pass's black.
const REFLECTION_FRAGMENT_SHADER_SOURCE: &str = r#"
        out vec4 fragColor;

        in highp vec3 worldPos;
        in vec3 worldNormal;
        in vec4 instanceColor;

        void main() {
            vec3 c = instanceColor.rgb * skyReflection(worldNormal, worldPos);
            fragColor = functorOutput(vec4(applyFog(c, worldPos), 1.0));
        }
"#;

/// The instanced `Scene.reflection` program and its uniforms.
struct ReflectionProgram {
    program: ShaderProgram,
    /// The skinned one's only.
    joints: Option<UniformLocation>,
    world: UniformLocation,
    local: UniformLocation,
    normal_matrix: UniformLocation,
    local_normal_matrix: UniformLocation,
    view: UniformLocation,
    projection: UniformLocation,
    base_color: UniformLocation,
    /// `None` when skinned, as in [`ForwardUniforms`].
    billboard_mode: Option<UniformLocation>,
    reflection: crate::material::reflection_material::ReflectionUniforms,
    fog: FogUniforms,
    output: crate::color_space::OutputEncodeUniform,
}

impl ReflectionProgram {
    fn new(gl: &glow::Context, shader_version: &str, skinned: bool) -> Self {
        let vertex = if skinned {
            let unit_normals = crate::material::reflection_material::UNIT_NORMALS;
            format!("{unit_normals}{}\n{}\n{}", instance_transform_glsl(6), SKINNING_GLSL, SKINNED_VERTEX_SHADER_SOURCE)
        } else {
            format!("{}\n{}", instance_transform_glsl(4), VERTEX_SHADER_SOURCE)
        };
        let program = build_program(
            gl,
            shader_version,
            &vertex,
            &format!(
                "{}\n{}\n{}",
                FOG_GLSL,
                crate::material::reflection_material::REFLECTION_GLSL,
                REFLECTION_FRAGMENT_SHADER_SOURCE
            ),
        );
        Self {
            world: program.get_uniform_location(gl, "world"),
            local: program.get_uniform_location(gl, "local"),
            normal_matrix: program.get_uniform_location(gl, "normalMatrix"),
            local_normal_matrix: program.get_uniform_location(gl, "localNormalMatrix"),
            view: program.get_uniform_location(gl, "view"),
            projection: program.get_uniform_location(gl, "projection"),
            base_color: program.get_uniform_location(gl, "baseColor"),
            billboard_mode: (!skinned).then(|| program.get_uniform_location(gl, "billboardMode")),
            joints: skinned.then(|| program.get_uniform_location(gl, "jointTransforms")),
            reflection: crate::material::reflection_material::ReflectionUniforms::get(&program, gl),
            fog: FogUniforms::get(&program, gl),
            output: crate::color_space::OutputEncodeUniform::get(&program, gl),
            program,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn set(
        &self,
        ctx: &RenderContext,
        world: &Matrix4<f32>,
        local: &Matrix4<f32>,
        projection: &Matrix4<f32>,
        view: &Matrix4<f32>,
        color: &cgmath::Vector4<f32>,
        base: f32,
        billboard: bool,
    ) {
        let p = &self.program;
        p.use_program(ctx.gl);
        p.set_uniform_matrix4(ctx.gl, &self.world, world);
        p.set_uniform_matrix4(ctx.gl, &self.local, local);
        p.set_uniform_matrix3(ctx.gl, &self.normal_matrix, &normal_matrix(world));
        p.set_uniform_matrix3(ctx.gl, &self.local_normal_matrix, &normal_matrix(local));
        p.set_uniform_matrix4(ctx.gl, &self.view, view);
        p.set_uniform_matrix4(ctx.gl, &self.projection, projection);
        p.set_uniform_vec4(ctx.gl, &self.base_color, color);
        if let Some(mode) = &self.billboard_mode {
            p.set_uniform_1i(ctx.gl, mode, billboard as i32);
        }
        self.reflection.set(p, ctx, base);
        self.fog.set(p, ctx.gl, ctx.fog, ctx.sky_gradient, &ctx.camera_pos);
        self.output.set(p, ctx.gl, ctx.output_srgb_encode, ctx.output_alpha());
    }
}

/// Which model an instanced VAO set belongs to.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) enum ModelKey {
    File(String),
    /// A `Model.skinned` value's id: unique, and forgotten when its buffers
    /// are deleted.
    Data(u64),
}

impl ModelKey {
    pub(super) fn of(handle: &super::ModelHandle) -> ModelKey {
        match handle {
            super::ModelHandle::File(file) => ModelKey::File(file.clone()),
            super::ModelHandle::Data(data) => ModelKey::Data(data.id()),
        }
    }
}

/// The programs, all built for the same number of views.
struct Programs {
    forward: ShaderProgram,
    forward_uniforms: ForwardUniforms,
    depth: ShaderProgram,
    depth_uniforms: DepthUniforms,
    // Lazily built (see `SkinnedPrograms`).
    skinned: Option<SkinnedPrograms>,
    // `Scene.reflection` templates' program and rigs', built on first use.
    reflection: Option<ReflectionProgram>,
    skinned_reflection: Option<ReflectionProgram>,
}

impl Programs {
    fn new(gl: &glow::Context, shader_version: &str) -> Self {
        let forward = build_program(
            gl,
            shader_version,
            &format!("{}\n{}", instance_transform_glsl(4), VERTEX_SHADER_SOURCE),
            &forward_fragment_source(),
        );
        let forward_uniforms = forward_uniforms_of(&forward, gl);

        let depth = build_program(
            gl,
            shader_version,
            &format!(
                "{}\n{}",
                instance_transform_glsl(4),
                DEPTH_VERTEX_SHADER_SOURCE
            ),
            &depth_fragment_source(),
        );
        let depth_uniforms = depth_uniforms_of(&depth, gl);

        Self {
            forward,
            forward_uniforms,
            depth,
            depth_uniforms,
            skinned: None,
            reflection: None,
            skinned_reflection: None,
        }
    }
}

/// Persistent GPU state for `Scene.instanced`'s hardware path.
pub(super) struct InstancedRenderer {
    meshes: HashMap<InstancedPrimitive, MeshBuffers>,
    // Keyed by the model's asset locator (or data id), so the entry count is
    // bounded by the model FILES a session actually instanced (data entries
    // go with their model's eviction) — a hot reload/evict
    // replaces the entry in place (each draw validates the cached VAOs
    // against the meshes' live vertex-buffer handles and rebuilds on
    // mismatch) instead of stranding a dead generation.
    model_meshes: HashMap<ModelKey, ModelInstancedState>,
    // The skinned twin — same state shape, but its VAOs enable the joint
    // channels and carry the instance layout at locations 6-8.
    skinned_model_meshes: HashMap<ModelKey, ModelInstancedState>,
    programs: PerView<Programs>,
    instance_buffers: InstanceBufferCache<glow::Buffer>,
    paint_buffers: InstanceBufferCache<glow::Buffer, PaintList>,
}

impl InstancedRenderer {
    pub(super) fn new() -> Self {
        Self {
            meshes: HashMap::new(),
            model_meshes: HashMap::new(),
            skinned_model_meshes: HashMap::new(),
            programs: PerView::new(),
            instance_buffers: InstanceBufferCache::default(),
            paint_buffers: InstanceBufferCache::default(),
        }
    }

    /// Start a frame: release instance buffers no longer drawn and zero the
    /// per-frame upload count. Idempotent per `frame` id.
    pub(super) fn begin_frame(&mut self, gl: &glow::Context, frame: u64) {
        let Some(mut released) = self.instance_buffers.begin_frame(frame) else {
            return;
        };
        released.extend(self.paint_buffers.begin_frame(frame).unwrap_or_default());
        let counters = crate::gpu_counters::gpu_counters();
        for buffer in released {
            unsafe { gl.delete_buffer(buffer) };
            counters.buffer_deleted();
        }
        counters.begin_instance_frame();
    }

    /// Delete the VAOs built over a model whose buffers are being deleted.
    pub(super) fn forget_model(&mut self, gl: &glow::Context, key: &ModelKey) {
        let counters = crate::gpu_counters::gpu_counters();
        for cache in [&mut self.model_meshes, &mut self.skinned_model_meshes] {
            for cached in cache.remove(key).iter().flat_map(|state| &state.meshes) {
                unsafe { gl.delete_vertex_array(cached.vao) };
                counters.vao_deleted();
            }
        }
    }

    /// Where `instances` reach, for culling. Acquires (and if new, uploads)
    /// the list's buffer as a draw would, so a culled node stays resident.
    pub(super) fn instance_extent(
        &mut self,
        gl: &glow::Context,
        instances: &InstanceList,
    ) -> super::instance_cache::InstanceExtent {
        self.acquire_instances(gl, instances).1
    }

    /// The retained buffer holding `instances`, uploaded only when its
    /// content is new to the cache.
    fn instance_buffer(&mut self, gl: &glow::Context, instances: &InstanceList) -> glow::Buffer {
        self.acquire_instances(gl, instances).0
    }

    fn acquire_instances(
        &mut self,
        gl: &glow::Context,
        instances: &InstanceList,
    ) -> (glow::Buffer, super::instance_cache::InstanceExtent) {
        acquire_buffer(gl, &mut self.instance_buffers, instances)
    }

    /// The retained buffer holding `paints`, uploaded only when new. Also
    /// what keeps a culled or hidden node's paints resident.
    pub(super) fn paint_buffer(&mut self, gl: &glow::Context, paints: &PaintList) -> glow::Buffer {
        acquire_buffer(gl, &mut self.paint_buffers, paints).0
    }

    fn mesh(&mut self, gl: &glow::Context, primitive: InstancedPrimitive) -> &mut MeshBuffers {
        // The billboard IS the quad mesh — only its draw-time placement
        // differs (`billboardMode`) — so both share ONE cache entry rather
        // than allocating duplicate VAO/VBO/EBO sets.
        let primitive = match primitive {
            InstancedPrimitive::Billboard => InstancedPrimitive::Quad,
            other => other,
        };
        self.meshes.entry(primitive).or_insert_with(|| {
            let (vertices, indices) = match primitive {
                InstancedPrimitive::Cube => cube_mesh_data(),
                InstancedPrimitive::Sphere => sphere_mesh_data(),
                InstancedPrimitive::Cylinder => cylinder_mesh_data(),
                InstancedPrimitive::Quad | InstancedPrimitive::Billboard => quad_mesh_data(),
                InstancedPrimitive::Plane => plane_mesh_data(),
            };
            let vertex_bytes = crate::terrain_renderer::slice_bytes(&vertices);
            let index_bytes = crate::terrain_renderer::slice_bytes(&indices);

            unsafe {
                let vao = gl.create_vertex_array().expect("instanced VAO");
                let vertex_buffer = gl.create_buffer().expect("instanced vertices");
                let index_buffer = gl.create_buffer().expect("instanced indices");
                let counters = crate::gpu_counters::gpu_counters();
                counters.vao_created();
                counters.buffer_created();
                counters.buffer_created();

                gl.bind_vertex_array(Some(vao));
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(vertex_buffer));
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, vertex_bytes, glow::STATIC_DRAW);
                counters.uploaded(vertex_bytes.len());
                gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(index_buffer));
                gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, index_bytes, glow::STATIC_DRAW);
                counters.uploaded(index_bytes.len());

                let stride = VertexPositionTexture::get_total_size() as i32;
                for (location, attribute) in VertexPositionTexture::get_vertex_attributes()
                    .iter()
                    .enumerate()
                {
                    gl.enable_vertex_attrib_array(location as u32);
                    match attribute.attribute_type {
                        VertexAttributeType::Float => gl.vertex_attrib_pointer_f32(
                            location as u32,
                            attribute.size,
                            glow::FLOAT,
                            false,
                            stride,
                            attribute.offset as i32,
                        ),
                    }
                }

                gl.bind_vertex_array(None);
                gl.bind_buffer(glow::ARRAY_BUFFER, None);

                MeshBuffers {
                    vao,
                    _vertex_buffer: vertex_buffer,
                    index_buffer,
                    index_count: indices.len() as i32,
                }
            }
        })
    }

    /// Draw one recognized PRIMITIVE instanced node — in the depth pass with
    /// the instanced depth program, otherwise with the forward program (unlit
    /// or lit per the template's material, or a normals/tangents diagnostic).
    pub(super) fn draw_primitive(
        &mut self,
        ctx: &RenderContext,
        template: &RecognizedPrimitive<'_>,
        instances: &InstanceList,
        paints: Option<&PaintList>,
        world: &Matrix4<f32>,
        projection: &Matrix4<f32>,
        view: &Matrix4<f32>,
    ) {
        let depth_pass = ctx.render_pass == RenderPass::DepthOnly;
        let billboard = template.primitive == InstancedPrimitive::Billboard;
        // Billboards cast no shadow: a light-facing depth quad would make the
        // camera-facing forward quad straddle its own shadow plane and
        // self-shadow, so billboarded copies skip the depth pass outright
        // (matching the CPU-expand arm in `Scene3D::render`).
        if depth_pass && billboard {
            return;
        }
        let instance_buffer = self.instance_buffer(ctx.gl, instances);
        // The depth pass reads no paint.
        let paint_buffer = paints
            .filter(|_| !depth_pass)
            .map(|paints| self.paint_buffer(ctx.gl, paints));
        // Scope the mutable mesh borrow: point the VAO at the instance
        // records, then carry only the Copy GL handles into the draw phase.
        let (index_buffer, index_count) = {
            let mesh = self.mesh(ctx.gl, template.primitive);
            unsafe {
                ctx.gl.bind_vertex_array(Some(mesh.vao));
                ctx.gl.bind_buffer(glow::ARRAY_BUFFER, Some(instance_buffer));
                instance_attrib_layout(ctx.gl, 4, true);
                paint_attrib(ctx.gl, paint_buffer);
                ctx.gl.bind_buffer(glow::ARRAY_BUFFER, None);
                // Primitives have no colour array.
                ctx.gl
                    .vertex_attrib_4_f32(MODEL_COLOR_LOCATION, 1.0, 1.0, 1.0, 1.0);
            }
            (mesh.index_buffer, mesh.index_count)
        };
        let programs = self
            .programs
            .get_or_insert_with(ctx, || Programs::new(ctx.gl, ctx.shader_version));
        if depth_pass {
            set_depth_uniforms(
                &programs.depth,
                &programs.depth_uniforms,
                ctx,
                world,
                &template.local,
                projection,
                view,
            );
        } else {
            // The textures recognition accepts on a primitive — a world-tiled
            // lit one, or a blend's — the caller bound to unit 0.
            let (color, lit, use_texture, world_tile, glow) = match template.material {
                MaterialDescription::Lit {
                    color,
                    world_tile,
                    glow,
                    ..
                } => (*color, true, world_tile.is_some(), *world_tile, *glow),
                MaterialDescription::Color(color)
                | MaterialDescription::Emissive { color, .. } => (*color, false, false, None, 0.0),
                MaterialDescription::Multiply { color, texture }
                | MaterialDescription::Additive { color, texture, .. } => {
                    (*color, false, texture.is_some(), None, 0.0)
                }
                // Recognition never accepts these; the arm exists only so
                // the match stays exhaustive if the enum grows.
                MaterialDescription::Texture(_) | MaterialDescription::SpriteTexture { .. } => {
                    (cgmath::vec4(1.0, 1.0, 1.0, 1.0), false, false, None, 0.0)
                }
            };
            match template.material {
                MaterialDescription::Additive {
                    fresnel: Some(base),
                    ..
                } => {
                    let reflection = programs.reflection.get_or_insert_with(|| {
                        ReflectionProgram::new(ctx.gl, ctx.shader_version, false)
                    });
                    reflection.set(ctx, world, &template.local, projection, view, &color, *base, billboard);
                }
                _ => set_forward_uniforms(
                    &programs.forward,
                    &programs.forward_uniforms,
                    ctx,
                    world,
                    &template.local,
                    projection,
                    view,
                    &color,
                    use_texture,
                    world_tile.unwrap_or(0.0),
                    lit,
                    1.0,
                    billboard,
                    glow,
                ),
            }
        }
        unsafe {
            ctx.gl
                .bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(index_buffer));
            ctx.gl.draw_elements_instanced(
                glow::TRIANGLES,
                index_count,
                glow::UNSIGNED_INT,
                0,
                instances.len() as i32,
            );
            ctx.gl.bind_vertex_array(None);
        }
    }

    /// Draw one recognized rigid-MODEL instanced node: one instanced call per
    /// mesh primitive that `draws` keeps (`Scene.modelParts`), each with its glTF base-color texture on unit 0 and
    /// its node transform composed into `local` — matching the textured
    /// shading (lit when the frame has lights) and shadow casting of the
    /// model's stamped equivalent.
    ///
    /// The caller has already resolved the model and verified it is rigid
    /// (no skeleton); an unloaded/failed model resolves to zero meshes and
    /// draws nothing here. Every mesh primitive's VAO reads the node's one
    /// retained instance buffer.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_model(
        &mut self,
        ctx: &RenderContext,
        key: &ModelKey,
        model: &Arc<Model>,
        draws: &dyn Fn(&crate::model::ModelMesh) -> bool,
        local: &Matrix4<f32>,
        instances: &InstanceList,
        world: &Matrix4<f32>,
        projection: &Matrix4<f32>,
        view: &Matrix4<f32>,
    ) {
        if model.meshes.is_empty() {
            return;
        }
        let depth_pass = ctx.render_pass == RenderPass::DepthOnly;
        let instance_buffer = self.instance_buffer(ctx.gl, instances);
        // Hydrate (if needed) and fetch the live GL handles fresh each draw —
        // the cache stores only what staleness detection needs; index buffers
        // and counts are read from here.
        let handles: Vec<MeshBufferHandles> = model
            .meshes
            .iter()
            .map(|mesh| mesh.mesh.buffers(ctx.gl))
            .collect();
        let vaos = unsafe {
            acquire_model_vaos(
                ctx.gl,
                &mut self.model_meshes,
                key,
                &handles,
                instance_buffer,
                false,
            )
        };
        // Location 7's array is disabled in the model VAOs — pin the generic
        // tint value to white (identity), matching the stamp's tint-ignoring
        // semantics for bare model templates (`tint_scene` leaves Model nodes
        // untouched). Generic attribute values are context state, so once per
        // node is enough.
        unsafe {
            ctx.gl.vertex_attrib_3_f32(7, 1.0, 1.0, 1.0);
            pin_identity_paint(ctx.gl);
        }
        let programs = self
            .programs
            .get_or_insert_with(ctx, || Programs::new(ctx.gl, ctx.shader_version));
        for ((mesh, live), vao) in model.meshes.iter().zip(handles.iter()).zip(vaos.iter()) {
            if !draws(mesh) {
                continue;
            }
            // glTF: a static mesh composes its NODE transform under the
            // template-internal transform (skinned models never reach here).
            let mesh_local = local * mesh.transform;
            if depth_pass {
                set_depth_uniforms(
                    &programs.depth,
                    &programs.depth_uniforms,
                    ctx,
                    world,
                    &mesh_local,
                    projection,
                    view,
                );
            } else {
                mesh.base_color_texture.bind(0, ctx);
                set_forward_uniforms(
                    &programs.forward,
                    &programs.forward_uniforms,
                    ctx,
                    world,
                    &mesh_local,
                    projection,
                    view,
                    &cgmath::vec4(1.0, 1.0, 1.0, 1.0),
                    true,
                    0.0,
                    // Lit when the frame has lights, and rough (no highlight),
                    // like the stamped draw's `LitMaterial::model`.
                    !ctx.lights.is_empty(),
                    0.0,
                    false,
                    0.0,
                );
            }
            unsafe {
                ctx.gl.bind_vertex_array(Some(*vao));
                ctx.gl
                    .bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(live.ebo));
                ctx.gl.draw_elements_instanced(
                    glow::TRIANGLES,
                    live.index_count,
                    glow::UNSIGNED_INT,
                    0,
                    instances.len() as i32,
                );
            }
        }
        unsafe {
            ctx.gl.bind_vertex_array(None);
        }
    }

    /// Draw one recognized SKINNED instanced node at the SHARED pose: the
    /// pose's joint palette uploads once, then one instanced call per mesh
    /// primitive that `draws` keeps — lit and textured like `SkinnedMaterial`'s stamped copies
    /// in the forward pass, skinning in the depth pass too (so animated
    /// copies cast a correctly deforming shadow).
    ///
    /// Per glTF, a skinned mesh's node transform is ignored (the skeleton
    /// carries the chain), so every primitive shares the template-local
    /// matrix unmodified.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_skinned_model(
        &mut self,
        ctx: &RenderContext,
        key: &ModelKey,
        model: &Arc<Model>,
        draws: &dyn Fn(&crate::model::ModelMesh) -> bool,
        bind_base_color: &dyn Fn(&crate::model::ModelMesh),
        joints: &[Matrix4<f32>],
        local: &Matrix4<f32>,
        instances: &InstanceList,
        world: &Matrix4<f32>,
        projection: &Matrix4<f32>,
        view: &Matrix4<f32>,
    ) {
        if model.meshes.is_empty() {
            return;
        }
        let depth_pass = ctx.render_pass == RenderPass::DepthOnly;
        let instance_buffer = self.instance_buffer(ctx.gl, instances);
        let handles: Vec<MeshBufferHandles> = model
            .meshes
            .iter()
            .map(|mesh| mesh.mesh.buffers(ctx.gl))
            .collect();
        // The programs compile on the first skinned draw (see
        // `SkinnedPrograms`).
        let all = self
            .programs
            .get_or_insert_with(ctx, || Programs::new(ctx.gl, ctx.shader_version));
        let programs = all
            .skinned
            .get_or_insert_with(|| SkinnedPrograms::new(ctx.gl, ctx.shader_version));
        let vaos = unsafe {
            acquire_model_vaos(
                ctx.gl,
                &mut self.skinned_model_meshes,
                key,
                &handles,
                instance_buffer,
                true,
            )
        };
        // The tint attribute (location 9) has no array in the skinned VAOs —
        // pin the generic value to white, matching the stamp's tint-ignoring
        // semantics for model templates.
        unsafe {
            ctx.gl.vertex_attrib_3_f32(9, 1.0, 1.0, 1.0);
        }
        // ONE palette upload per node, pass and program — the shared-pose
        // contract.
        let (program, joints_loc) = if depth_pass {
            (&programs.depth, &programs.depth_joints)
        } else {
            (&programs.forward, &programs.forward_joints)
        };
        let joint_matrices = crate::model::flatten_joint_matrices(joints);
        let (mut posed, mut posed_reflection) = (false, false);
        for ((mesh, live), vao) in model.meshes.iter().zip(handles.iter()).zip(vaos.iter()) {
            if !draws(mesh) {
                continue;
            }
            let reflects = matches!(mesh.layer, Some(GroupLayer::Reflection(_)));
            if !reflects && !std::mem::replace(&mut posed, true) {
                program.use_program(ctx.gl);
                program.set_uniform_matrix4fv(ctx.gl, joints_loc, &joint_matrices);
            }
            if depth_pass {
                set_depth_uniforms(
                    &programs.depth,
                    &programs.depth_uniforms,
                    ctx,
                    world,
                    local,
                    projection,
                    view,
                );
            } else if let Some(GroupLayer::Reflection(base)) = mesh.layer {
                let reflection = all
                    .skinned_reflection
                    .get_or_insert_with(|| ReflectionProgram::new(ctx.gl, ctx.shader_version, true));
                let white = cgmath::vec4(1.0, 1.0, 1.0, 1.0);
                reflection.set(ctx, world, local, projection, view, &white, base, false);
                if let Some(joints) = reflection.joints.as_ref().filter(|_| !std::mem::replace(&mut posed_reflection, true)) {
                    reflection.program.set_uniform_matrix4fv(ctx.gl, joints, &joint_matrices);
                }
            } else {
                bind_base_color(mesh);
                set_forward_uniforms(
                    &programs.forward,
                    &programs.forward_uniforms,
                    ctx,
                    world,
                    local,
                    projection,
                    view,
                    &cgmath::vec4(1.0, 1.0, 1.0, 1.0),
                    true,
                    0.0,
                    !mesh.unlit,
                    1.0,
                    false,
                    0.0,
                );
            }
            unsafe {
                ctx.gl.bind_vertex_array(Some(*vao));
                ctx.gl
                    .bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(live.ebo));
                ctx.gl.draw_elements_instanced(
                    glow::TRIANGLES,
                    live.index_count,
                    glow::UNSIGNED_INT,
                    0,
                    instances.len() as i32,
                );
            }
            crate::gpu_counters::gpu_counters().skinned_drawn();
        }
        unsafe {
            ctx.gl.bind_vertex_array(None);
        }
    }
}

/// Compile and link one instanced program.
fn build_program(
    gl: &glow::Context,
    shader_version: &str,
    vertex_source: &str,
    fragment_source: &str,
) -> ShaderProgram {
    let vertex = Shader::build(gl, ShaderType::Vertex, vertex_source, shader_version);
    let fragment = Shader::build(gl, ShaderType::Fragment, fragment_source, shader_version);
    ShaderProgram::link(gl, &vertex, &fragment)
}

/// The forward fragment source shared by the plain and skinned programs.
fn forward_fragment_source() -> String {
    format!(
        "{}\n{}\n{}\n{}",
        FOG_GLSL,
        lighting_glsl(),
        crate::material::WORLD_TEXTURE_GLSL,
        FRAGMENT_SHADER_SOURCE
    )
}

/// The depth fragment source shared by the plain and skinned programs.
fn depth_fragment_source() -> String {
    format!(
        "{}\n{}",
        crate::material::depth_material::PACK_DEPTH_GLSL,
        DEPTH_FRAGMENT_SHADER_SOURCE
    )
}

/// Acquire one model's instanced GPU state — apply the staleness
/// guard, build the state on miss, upload the instance records ONCE into the
/// shared buffer — and return the per-mesh VAOs (Copy handles, so no borrow
/// is carried into the draw loop).
///
/// Fetch (or build) a model's instanced VAOs and point each at
/// `instance_buffer`.
///
/// Staleness: a file entry is keyed by asset locator, so an asset
/// evict/hot-reload (a NEW Arc with new GL buffers) shows up as a
/// vertex-buffer mismatch — drop the whole entry and rebuild. A deleted
/// VBO's name can be reused, so whatever deletes a model's buffers forgets
/// its entry first (`forget_model`): data models (whose keys are never
/// reused) and released URL versions. Other file models' VBOs are never
/// deleted, so for them a handle mismatch is a reliable staleness signal.
unsafe fn acquire_model_vaos(
    gl: &glow::Context,
    cache: &mut HashMap<ModelKey, ModelInstancedState>,
    key: &ModelKey,
    handles: &[MeshBufferHandles],
    instance_buffer: glow::Buffer,
    skinned: bool,
) -> Vec<glow::VertexArray> {
    let stale = cache.get(key).is_some_and(|state| {
        state.meshes.len() != handles.len()
            || state
                .meshes
                .iter()
                .zip(handles.iter())
                .any(|(cached, live)| cached.vertex_buffer != live.vbo)
    });
    if stale {
        let state = cache.remove(key).expect("checked above");
        let counters = crate::gpu_counters::gpu_counters();
        for cached in &state.meshes {
            gl.delete_vertex_array(cached.vao);
            counters.vao_deleted();
        }
    }
    let state = match cache.get_mut(key) {
        Some(state) => state,
        None => {
            let state = create_model_state(gl, handles, skinned);
            cache.entry(key.clone()).or_insert(state)
        }
    };
    gl.bind_buffer(glow::ARRAY_BUFFER, Some(instance_buffer));
    for cached in &state.meshes {
        gl.bind_vertex_array(Some(cached.vao));
        instance_attrib_layout(gl, if skinned { 6 } else { 4 }, false);
    }
    gl.bind_vertex_array(None);
    gl.bind_buffer(glow::ARRAY_BUFFER, None);
    state.meshes.iter().map(|cached| cached.vao).collect()
}

/// Create a model's instanced GPU state: a VAO per mesh primitive with the
/// mesh attributes from the mesh's own VBO (the instance layout is pointed
/// per draw, at the drawn node's retained buffer).
///
/// Rigid (`skinned == false`): the joint/weight channels are skipped —
/// their locations 4/5 carry the instance TRS instead (base 4). Skinned:
/// every mesh channel is enabled (joints/weights at 4/5 feed the palette
/// blend) and the instance layout sits at locations 6-8. Either way the
/// vertex colour moves to `MODEL_COLOR_LOCATION`.
///
/// No tint attribute either way: a bare model template has no material
/// colors for the tint to multiply, so the STAMP ignores it — the hardware
/// paths pin the tint location's generic value instead.
unsafe fn create_model_state(
    gl: &glow::Context,
    handles: &[MeshBufferHandles],
    skinned: bool,
) -> ModelInstancedState {
    let counters = crate::gpu_counters::gpu_counters();
    let meshes = handles
        .iter()
        .map(|live| {
            let vao = gl.create_vertex_array().expect("model instanced VAO");
            counters.vao_created();
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(live.vbo));
            let stride = VertexPositionTextureSkinned::get_total_size() as i32;
            for (location, attribute) in VertexPositionTextureSkinned::get_vertex_attributes()
                .iter()
                .enumerate()
            {
                // On the rigid path, joints/weights sit at locations 4/5 —
                // exactly where the instance channels live — and rigid
                // meshes never read them, so leave those arrays disabled by
                // CHANNEL (not by positional prefix, which would silently
                // mis-bind if the attribute table were ever reordered).
                if !skinned
                    && matches!(
                        attribute.attribute_channel,
                        BuiltInVertexChannel::JointIndices | BuiltInVertexChannel::JointWeights
                    )
                {
                    continue;
                }
                // The colour's own index is an instance channel here.
                let location = match attribute.attribute_channel {
                    BuiltInVertexChannel::Color => MODEL_COLOR_LOCATION,
                    _ => location as u32,
                };
                gl.enable_vertex_attrib_array(location);
                match attribute.attribute_type {
                    VertexAttributeType::Float => gl.vertex_attrib_pointer_f32(
                        location,
                        attribute.size,
                        glow::FLOAT,
                        false,
                        stride,
                        attribute.offset as i32,
                    ),
                }
            }
            gl.bind_vertex_array(None);
            ModelMeshVao {
                vao,
                vertex_buffer: live.vbo,
            }
        })
        .collect();
    gl.bind_buffer(glow::ARRAY_BUFFER, None);
    ModelInstancedState { meshes }
}

/// Look up the shared forward-uniform set on a freshly linked program (the
/// plain and skinned forward programs share one uniform contract).
fn forward_uniforms_of(program: &ShaderProgram, gl: &glow::Context) -> ForwardUniforms {
    ForwardUniforms {
        world: program.get_uniform_location(gl, "world"),
        local: program.get_uniform_location(gl, "local"),
        normal_matrix: program.get_uniform_location(gl, "normalMatrix"),
        local_normal_matrix: program.get_uniform_location(gl, "localNormalMatrix"),
        view: program.get_uniform_location(gl, "view"),
        projection: program.get_uniform_location(gl, "projection"),
        base_color: program.get_uniform_location(gl, "baseColor"),
        texture1: program.get_uniform_location(gl, "texture1"),
        use_texture: program.get_uniform_location(gl, "useTexture"),
        world_tile: program.get_uniform_location(gl, "worldTile"),
        material_mode: program.get_uniform_location(gl, "materialMode"),
        debug_mode: program.get_uniform_location(gl, "debugMode"),
        specular_scale: program.get_uniform_location(gl, "specularScale"),
        material_glow: program.get_uniform_location(gl, "materialGlow"),
        billboard_mode: program.find_uniform_location(gl, "billboardMode"),
        lighting: LightingUniforms::get(program, gl),
        fog: FogUniforms::get(program, gl),
        output: crate::color_space::OutputEncodeUniform::get(program, gl),
    }
}

/// Look up the shared depth-uniform set (plain and skinned depth programs).
fn depth_uniforms_of(program: &ShaderProgram, gl: &glow::Context) -> DepthUniforms {
    DepthUniforms {
        world: program.get_uniform_location(gl, "world"),
        local: program.get_uniform_location(gl, "local"),
        view: program.get_uniform_location(gl, "view"),
        projection: program.get_uniform_location(gl, "projection"),
    }
}

/// Set a depth program's uniforms for one instanced draw.
fn set_depth_uniforms(
    program: &ShaderProgram,
    u: &DepthUniforms,
    ctx: &RenderContext,
    world: &Matrix4<f32>,
    local: &Matrix4<f32>,
    projection: &Matrix4<f32>,
    view: &Matrix4<f32>,
) {
    program.use_program(ctx.gl);
    program.set_uniform_matrix4(ctx.gl, &u.world, world);
    program.set_uniform_matrix4(ctx.gl, &u.local, local);
    program.set_uniform_matrix4(ctx.gl, &u.view, view);
    program.set_uniform_matrix4(ctx.gl, &u.projection, projection);
}

/// Set a forward program's uniforms for one instanced draw.
#[allow(clippy::too_many_arguments)]
fn set_forward_uniforms(
    program: &ShaderProgram,
    u: &ForwardUniforms,
    ctx: &RenderContext,
    world: &Matrix4<f32>,
    local: &Matrix4<f32>,
    projection: &Matrix4<f32>,
    view: &Matrix4<f32>,
    color: &cgmath::Vector4<f32>,
    use_texture: bool,
    // > 0: box-map the texture by world position.
    world_tile: f32,
    lit: bool,
    // Multiplies the lit mode's highlight (0 for rough static models).
    specular: f32,
    billboard: bool,
    glow: f32,
) {
    let p = program;
    p.use_program(ctx.gl);
    p.set_uniform_matrix4(ctx.gl, &u.world, world);
    p.set_uniform_matrix4(ctx.gl, &u.local, local);
    p.set_uniform_matrix3(ctx.gl, &u.normal_matrix, &normal_matrix(world));
    p.set_uniform_matrix3(ctx.gl, &u.local_normal_matrix, &normal_matrix(local));
    p.set_uniform_matrix4(ctx.gl, &u.view, view);
    p.set_uniform_matrix4(ctx.gl, &u.projection, projection);
    p.set_uniform_vec4(ctx.gl, &u.base_color, color);
    p.set_uniform_1i(ctx.gl, &u.texture1, 0);
    p.set_uniform_1i(ctx.gl, &u.use_texture, use_texture as i32);
    p.set_uniform_1f(ctx.gl, &u.world_tile, world_tile);
    p.set_uniform_1i(ctx.gl, &u.material_mode, lit as i32);
    p.set_uniform_1f(ctx.gl, &u.specular_scale, specular);
    p.set_uniform_1f(ctx.gl, &u.material_glow, glow.clamp(0.0, 1.0));
    let debug_mode = match ctx.debug_render_mode {
        DebugRenderMode::Normals => 1,
        DebugRenderMode::Tangents => 2,
        DebugRenderMode::Default | DebugRenderMode::Transparent | DebugRenderMode::Physics => 0,
    };
    p.set_uniform_1i(ctx.gl, &u.debug_mode, debug_mode);
    if let Some(billboard_mode) = &u.billboard_mode {
        p.set_uniform_1i(ctx.gl, billboard_mode, billboard as i32);
    }
    u.lighting.set(p, ctx, view);
    u.fog.set(p, ctx.gl, ctx.fog, ctx.sky_gradient, &ctx.camera_pos);
    u.output.set(p, ctx.gl, ctx.output_srgb_encode, ctx.output_alpha());
}

/// Upload the instance records into the currently bound `ARRAY_BUFFER`.
/// Deliberately monotonic: capacity follows the high-water mark for the
/// process lifetime (like every other persistent renderer cache here) rather
/// than shrinking per frame.
unsafe fn upload_instances(gl: &glow::Context, bytes: &[u8], capacity: &mut usize) {
    if bytes.len() > *capacity {
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::DYNAMIC_DRAW);
        *capacity = bytes.len();
    } else {
        gl.buffer_sub_data_u8_slice(glow::ARRAY_BUFFER, 0, bytes);
    }
    crate::gpu_counters::gpu_counters().instance_uploaded(bytes.len());
}

/// Declare the per-instance attribute layout — TRS at locations
/// `base`/`base+1`/`base+2` (matching `instance_transform_glsl(base)`), tint
/// at `base+3` when `with_tint` — on the currently bound VAO, sourced from
/// the currently bound `ARRAY_BUFFER`. Kept in ONE place so the primitive
/// and model VAOs cannot drift from the shaders' shared location contract.
unsafe fn instance_attrib_layout(gl: &glow::Context, base: u32, with_tint: bool) {
    let instance_stride = size_of::<InstanceData>() as i32;
    let channels = [
        (base, 3, offset_of!(InstanceData, position)),
        (base + 1, 4, offset_of!(InstanceData, rotation)),
        (base + 2, 3, offset_of!(InstanceData, scale)),
        (base + 3, 3, offset_of!(InstanceData, tint)),
    ];
    // Runs per draw (pointing a VAO at the node's buffer): no allocation.
    let used = if with_tint { 4 } else { 3 };
    for &(location, size, offset) in &channels[..used] {
        gl.enable_vertex_attrib_array(location);
        gl.vertex_attrib_pointer_f32(
            location,
            size,
            glow::FLOAT,
            false,
            instance_stride,
            offset as i32,
        );
        gl.vertex_attrib_divisor(location, 1);
    }
}

/// The buffer `cache` retains for `records`, uploading them when their
/// content is new to it.
fn acquire_buffer<L: Records>(
    gl: &glow::Context,
    cache: &mut InstanceBufferCache<glow::Buffer, L>,
    records: &L,
) -> (glow::Buffer, L::Extent) {
    let acquired = cache.acquire(records, || {
        crate::gpu_counters::gpu_counters().buffer_created();
        unsafe { gl.create_buffer().expect("instance data") }
    });
    if let Some(capacity) = acquired.upload {
        unsafe {
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(acquired.buffer));
            upload_instances(gl, crate::terrain_renderer::slice_bytes(records), capacity);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
        }
    }
    (acquired.buffer, acquired.extent)
}

/// Point [`PAINT_LOCATION`] of the bound VAO at `buffer`'s paints, or (with
/// none) disable its array and pin the identity paint.
unsafe fn paint_attrib(gl: &glow::Context, buffer: Option<glow::Buffer>) {
    match buffer {
        Some(buffer) => {
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
            gl.enable_vertex_attrib_array(PAINT_LOCATION);
            gl.vertex_attrib_pointer_f32(
                PAINT_LOCATION,
                4,
                glow::FLOAT,
                false,
                size_of::<PaintData>() as i32,
                0,
            );
            gl.vertex_attrib_divisor(PAINT_LOCATION, 1);
        }
        None => {
            gl.disable_vertex_attrib_array(PAINT_LOCATION);
            pin_identity_paint(gl);
        }
    }
}

/// The paint location's generic value (context state, read wherever its
/// array is disabled): white tint, no glow.
unsafe fn pin_identity_paint(gl: &glow::Context) {
    gl.vertex_attrib_4_f32(PAINT_LOCATION, 1.0, 1.0, 1.0, 0.0);
}
