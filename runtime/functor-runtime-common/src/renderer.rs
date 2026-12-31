use std::sync::Arc;

use cgmath::{Matrix4, SquareMatrix};
use glow::HasContext;

use crate::asset::AssetCache;
use crate::material::BasicMaterial;
use crate::portal::{Eye, Place, Views};
use crate::shadow::{self, ShadowMap};
use crate::{
    BlendMode, Camera, Camera2D, DebugRenderMode, Frame, FrameTime, Light, OpacityStage, RenderContext,
    RenderPass, Scene3D, SceneContext, ShadowUniforms, TransparentDraw, Viewport,
};

/// Enough authored color to keep the scene readable while opaque diagnostic
/// lines remain dominant through it.
const TRANSPARENT_DEBUG_ALPHA: f32 = 0.2;

/// Render one `Frame` to the currently-bound (default) framebuffer.
///
/// This is the *shared* per-frame render path: the desktop, web, and XR shells
/// call this with their own GL context, so the shadow + forward orchestration
/// lives in one type-checked place instead of drifting between platforms. The
/// shells keep only what is genuinely platform-specific: creating the GL
/// context, obtaining the `Frame`, computing the viewport, input, and capture.
///
/// Steps, mirroring what each shell used to do inline:
/// 1. Render-target passes — each declared target's inner frame gets its own
///    shadow + forward pass into the target's offscreen texture, in declaration
///    order (the single shadow map is re-rendered per pass, so each pass sees
///    its own lights' shadows). Double-buffered: the main pass samples the image
///    written *this* frame; a target sampling itself sees *last* frame's.
/// 2. Shadow pass — render the scene into `shadow_map` from the first
///    shadow-casting light (directional or spot), producing `ShadowUniforms`.
/// 3. Forward pass — clear, each `Frame.withPortal` frame in view into its
///    opening, then `Scene3D::render` with the lights + shadow map.
/// 4. Sprite passes — ordered orthographic, alpha-blended layers above 3D.
///
/// Known MVP cost: a shell that calls `render_frame` more than once per game
/// frame (stereo, one call per eye) re-renders the non-retained target passes
/// each call — redundant work, and a *self-sampling* target sees the previous
/// call's image (the other eye's) rather than the previous game frame's. Correct
/// output per call; splitting target passes from the per-eye main pass is the
/// eventual fix.
pub fn render_frame(
    gl: &glow::Context,
    shader_version: &str,
    asset_cache: Arc<AssetCache>,
    scene_context: &SceneContext,
    shadow_map: &ShadowMap,
    frame: &Frame,
    // The camera to render from — usually `&frame.camera`; stereo shells pass
    // each per-eye camera (`Camera::stereo_eyes`) with a per-eye viewport.
    camera: &Camera,
    frame_time: FrameTime,
    viewport: Viewport,
    debug_render_mode: DebugRenderMode,
) {
    render_frame_inner(
        gl,
        shader_version,
        asset_cache,
        scene_context,
        shadow_map,
        frame,
        camera,
        None,
        None,
        None,
        None,
        frame_time,
        viewport,
        debug_render_mode,
    );
}

/// Render a frame with shell-owned overrides for its main 3D camera and/or
/// ordered 2D layer cameras. Render-target passes retain their authored
/// cameras, terrain LOD/culling retains `frame.camera`, and the frame itself is
/// never mutated. A debug observer can therefore inspect what the real camera
/// selected without becoming the culling camera.
#[allow(clippy::too_many_arguments)]
pub fn render_frame_with_view(
    gl: &glow::Context,
    shader_version: &str,
    asset_cache: Arc<AssetCache>,
    scene_context: &SceneContext,
    shadow_map: &ShadowMap,
    frame: &Frame,
    camera: &Camera,
    sprite_cameras: Option<&[Camera2D]>,
    frame_time: FrameTime,
    viewport: Viewport,
    debug_render_mode: DebugRenderMode,
) {
    render_frame_inner(
        gl,
        shader_version,
        asset_cache,
        scene_context,
        shadow_map,
        frame,
        camera,
        sprite_cameras,
        None,
        None,
        None,
        frame_time,
        viewport,
        debug_render_mode,
    );
}

/// Render one `Frame` using an externally supplied projection matrix for the
/// main pass. XR shells use this to preserve the runtime's exact asymmetric
/// per-eye frustum. `lod_camera`, `lod_view_projections`, and the shared LOD
/// scale describe the tracked stereo pair used by both eye calls, so terrain
/// draws the union of both eye frusta without regenerating per eye.
/// Calls sharing `terrain_frame_id` must render the same frame: the second
/// reuses the first's main shadow map. Render-target passes retain their own
/// cameras and ordinary symmetric projections.
#[allow(clippy::too_many_arguments)]
pub fn render_frame_with_projection(
    gl: &glow::Context,
    shader_version: &str,
    asset_cache: Arc<AssetCache>,
    scene_context: &SceneContext,
    shadow_map: &ShadowMap,
    frame: &Frame,
    camera: &Camera,
    projection_matrix: &Matrix4<f32>,
    lod_camera: &Camera,
    lod_view_projections: &[Matrix4<f32>],
    lod_projection_scale: f32,
    lod_viewport_height: f32,
    terrain_frame_id: u64,
    sprite_cameras: Option<&[Camera2D]>,
    frame_time: FrameTime,
    viewport: Viewport,
    debug_render_mode: DebugRenderMode,
) {
    render_frame_inner(
        gl,
        shader_version,
        asset_cache,
        scene_context,
        shadow_map,
        frame,
        camera,
        sprite_cameras,
        Some(projection_matrix),
        Some((
            lod_camera,
            lod_view_projections,
            lod_projection_scale,
            lod_viewport_height,
        )),
        Some(terrain_frame_id),
        frame_time,
        viewport,
        debug_render_mode,
    );
}

#[allow(clippy::too_many_arguments)]
fn render_frame_inner(
    gl: &glow::Context,
    shader_version: &str,
    asset_cache: Arc<AssetCache>,
    scene_context: &SceneContext,
    shadow_map: &ShadowMap,
    frame: &Frame,
    camera: &Camera,
    sprite_cameras: Option<&[Camera2D]>,
    projection_matrix: Option<&Matrix4<f32>>,
    lod_view: Option<(&Camera, &[Matrix4<f32>], f32, f32)>,
    terrain_frame_id: Option<u64>,
    frame_time: FrameTime,
    viewport: Viewport,
    debug_render_mode: DebugRenderMode,
) {
    scene_context.begin_frame(gl, terrain_frame_id);
    scene_context.release_superseded(gl, &asset_cache);

    // The caller's render target, restored after every target pass below.
    // Captured BEFORE the ensure phase — (re)allocating buffers leaves the
    // binding on `None`.
    let previous_fbo = ambient_framebuffer(gl);
    // The ONE derivation of the encode decision (see `crate::color_space`):
    // render-target passes draw into SRGB8_ALPHA8 attachments (hardware
    // encodes → epilogue off, clear colors decoded to linear); the main pass
    // draws into the caller's framebuffer, whose colorspace the shell declared
    // once at init.
    let shell_encode = scene_context.output_srgb_encode();

    // Allocate buffers for EVERY declared target up front, so a target whose
    // scene samples a later-declared target reads last frame's image (initially
    // the clear color) rather than the magenta fallback. A duplicate id is a
    // game bug (two passes fighting over one texture — and, at different sizes,
    // buffer churn every frame): first declaration wins, the rest are skipped.
    let mut declared = std::collections::HashSet::new();
    for pass in &frame.render_targets {
        if declared.insert(pass.target.id.as_str()) {
            // A live web page sized it: its stand-in's size may differ.
            if scene_context.web_page_fills(&pass.target.id) {
                continue;
            }
            scene_context.ensure_render_target(gl, &pass.target, pass.frame.resolved_clear_color());
        } else {
            scene_context.warn_once(
                &format!("duplicate:{}", pass.target.id),
                &format!(
                    "[render-target] \"{}\" is declared more than once in a \
frame — only the first declaration is rendered",
                    pass.target.id
                ),
            );
        }
    }

    let stamp = asset_cache.settled_revision().map(|revision| (revision, debug_render_mode));
    let mut rendered = std::collections::HashSet::new();
    for pass in &frame.render_targets {
        if !rendered.insert(pass.target.id.as_str()) {
            continue;
        }
        // A pass that would draw what the target shows is skipped (the
        // other eye of a stereo pair, or an unchanged memoized pane).
        if !scene_context.target_pass_due(&pass.target.id, &pass.frame, stamp) {
            continue;
        }
        if !pass.frame.render_targets.is_empty() {
            scene_context.warn_once(
                &format!("nested:{}", pass.target.id),
                &format!(
                    "[render-target] \"{}\": nested render targets inside a \
target frame are ignored (depth 1 only)",
                    pass.target.id
                ),
            );
        }
        if !pass.frame.ui_targets.is_empty() {
            scene_context.warn_once(
                &format!("nested-ui:{}", pass.target.id),
                &format!(
                    "[render-target] \"{}\": ui targets inside a target frame \
are ignored — declare Frame.withUiTarget on the main frame",
                    pass.target.id
                ),
            );
        }

        if !pass.frame.portals.is_empty() {
            scene_context.warn_once(
                &format!("nested-portal:{}", pass.target.id),
                &format!(
                    "[render-target] \"{}\": portals inside a target frame are ignored",
                    pass.target.id
                ),
            );
        }

        if !pass.frame.web_pages.is_empty() {
            scene_context.warn_once(
                &format!("nested-web:{}", pass.target.id),
                &format!(
                    "[render-target] \"{}\": web pages inside a target frame \
are ignored — declare Frame.withWebPage on the main frame",
                    pass.target.id
                ),
            );
        }

        let shadow = shadow_pass(
            gl,
            shader_version,
            asset_cache.clone(),
            frame_time.clone(),
            &pass.frame.lights,
            &pass.frame.scene,
            scene_context,
            shadow_map,
        );

        // ensure_render_target above guarantees the entry exists. The handles
        // are Copy — the cache borrow is released before rendering, which
        // re-borrows it for material texture lookups.
        let (fbo, width, height) = scene_context
            .render_target_write(&pass.target.id)
            .expect("render target buffers were just ensured");
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.viewport(0, 0, width as i32, height as i32);
            // The FBO owns the whole texture — no scissoring wanted (the main
            // pass re-enables it, clipped to its viewport pane).
            gl.disable(glow::SCISSOR_TEST);
            // sRGB attachment: the authored clear decodes to linear and the
            // hardware encodes it back on write, so the stored bytes are the
            // authored color.
            let [r, g, b] =
                crate::color_space::srgb_to_linear3(pass.frame.resolved_clear_color());
            gl.clear_color(r, g, b, 1.0);
            crate::color_space::set_srgb_write(gl, true);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
        }
        forward_pass(
            gl,
            shader_version,
            asset_cache.clone(),
            scene_context,
            &pass.frame.scene,
            &pass.frame.lights,
            &pass.frame.camera,
            frame_time.clone(),
            debug_render_mode,
            shadow,
            pass.frame.fog.as_ref(),
            pass.frame.drawn_skybox(),
            pass.frame.drawn_sky_gradient(),
            pass.frame.reflection_sky(),
            // A target has no camera feed under it: always the stand-in room.
            pass.frame.passthrough,
            pass.frame.fog_cull_distance(),
            pass.frame.drawn_stand_in_room(false),
            None,
            None,
            None,
            None,
            width as f32 / height as f32,
            height as f32,
            &pass.frame.camera,
            None,
            None,
            None,
            None,
            None,
            None,
            false,
            // sRGB attachment — the hardware encodes; the epilogue must not.
            false,
        );
        render_sprite_layers(
            gl,
            shader_version,
            asset_cache.clone(),
            scene_context,
            &pass.frame,
            frame_time.clone(),
            Viewport::new(width, height),
            None,
            false,
        );
        crate::color_space::set_srgb_write(gl, false);
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, previous_fbo);
        }
        scene_context.finish_render_target_write(gl, &pass.target.id);
        scene_context.record_target_pass(&pass.target.id, &pass.frame, stamp);
    }

    // The light matrix is view-independent, so a stereo pair (one external
    // frame id) renders the main shadow map once and the second eye reuses
    // it. Target passes above overwrite the map and clear the cache.
    let shadow = match (terrain_frame_id, scene_context.main_shadow.get()) {
        (Some(id), Some((cached_id, shadow))) if cached_id == id => shadow,
        _ => {
            let shadow = shadow_pass(
                gl,
                shader_version,
                asset_cache.clone(),
                frame_time.clone(),
                &frame.lights,
                &frame.scene,
                scene_context,
                shadow_map,
            );
            scene_context
                .main_shadow
                .set(terrain_frame_id.map(|id| (id, shadow)));
            shadow
        }
    };

    // The main pass's projection: the shell's exact one (XR) or the camera's.
    let main_projection = projection_matrix
        .copied()
        .unwrap_or_else(|| camera.projection_matrix(viewport.aspect()));
    // `Xr.scene`'s environment depth for this pass: the device's, or the
    // stand-in room rendered depth-only from this pass's camera.
    let environment_depth = crate::environment_depth::prepare(
        gl,
        shader_version,
        asset_cache.clone(),
        frame_time.clone(),
        scene_context,
        frame,
        camera.view_matrix(),
        main_projection,
        viewport,
    );
    // Read it back every few frames for the fused room (`Frame.withFusedRoom`).
    scene_context.read_back_environment_depth(
        gl,
        shader_version,
        environment_depth,
        frame.fused_room.is_some(),
    );

    // The frame this eye is in, and those it sees through openings.
    let Views { inside, place, through } = Views::of(frame, camera.eye);
    // Terrain picks its detail from the stable center camera and its frusta.
    let (lod_camera, lod_projections) = lod_view.map_or((&frame.camera, None), |(c, p, _, _)| (c, Some(p)));
    let lod_projections_at = |place: Place| lod_projections.map(|main| place.view_projections(main));
    // The environment depth is where the main frame's coordinates have it.
    let environment_depth = place.room(environment_depth);
    // One shadow map, filled from this frame's own scene and lights.
    let shadow_of = |drawn: &Frame| shadow.filter(|_| std::ptr::eq(drawn, frame));
    // A non-sRGB surface stores the authored clear as-is (the epilogue encodes
    // only shader writes); an sRGB surface (Quest) encodes it in hardware, so
    // decode it here. Either way the surface holds the authored color.
    let background_of = |drawn: &Frame| {
        if shell_encode {
            drawn.resolved_clear_color()
        } else {
            crate::color_space::srgb_to_linear3(drawn.resolved_clear_color())
        }
    };

    // Main (forward) pass into the bound framebuffer, at the viewport's
    // sub-rectangle (x,y default to 0 = full window). The scissor clips the clear
    // and draws to that sub-rectangle, so several views can share one
    // framebuffer (stereo renders one eye per half). Reset the clear color (the
    // shadow pass cleared its depth-color buffer to white).
    unsafe {
        gl.viewport(
            viewport.x as i32,
            viewport.y as i32,
            viewport.width as i32,
            viewport.height as i32,
        );
        gl.scissor(
            viewport.x as i32,
            viewport.y as i32,
            viewport.width as i32,
            viewport.height as i32,
        );
        gl.enable(glow::SCISSOR_TEST);
        let [r, g, b] = background_of(inside);
        // A passthrough frame over a composited camera feed clears to
        // transparent black: geometry then writes premultiplied color + alpha
        // (opaque = 1), and the compositor shows the feed wherever alpha < 1.
        if inside.passthrough && scene_context.passthrough_composited() {
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
        } else {
            gl.clear_color(r, g, b, 1.0);
        }
        gl.clear_stencil(0);
        gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT | glow::STENCIL_BUFFER_BIT);
    }

    // The transparent view blends over one background and resets depth midway:
    // no openings there.
    let openings = || {
        let scene = |seen: &Frame, place: Place, clipped: &Matrix4<f32>| {
            let lod_moved = lod_projections_at(place);
            if !std::ptr::eq(seen, frame) && seen.lights.iter().any(Light::casts_shadows) {
                scene_context.warn_once(
                    "portal-shadows",
                    "[portal] a frame seen through Frame.withPortal casts no shadows",
                );
            }
            scene_context.through_opening.set(true);
            forward_pass(
                gl,
                shader_version,
                asset_cache.clone(),
                scene_context,
                &seen.scene,
                &seen.lights,
                &place.camera(camera),
                frame_time.clone(),
                debug_render_mode,
                shadow_of(seen),
                seen.fog.as_ref(),
                seen.drawn_skybox(),
                seen.drawn_sky_gradient(),
                seen.reflection_sky(),
                false,
                seen.fog_cull_distance(),
                None,
                None,
                None,
                None,
                None,
                viewport.aspect(),
                viewport.height as f32,
                &place.camera(lod_camera),
                lod_moved.as_deref(),
                lod_view.map(|(_, _, projection_scale, _)| projection_scale),
                lod_view.map(|(_, _, _, viewport_height)| viewport_height),
                Some(&main_projection),
                Some(clipped),
                None,
                false,
                shell_encode,
            );
            scene_context.through_opening.set(false);
        };
        scene_context.portal_mask(gl, shader_version).draw(
            gl,
            &Eye {
                projection: &main_projection,
                camera,
                place,
                background: &background_of,
                scene: &scene,
            },
            &through,
        );
    };
    let openings = (!through.is_empty() && debug_render_mode != DebugRenderMode::Transparent).then_some(&openings as &dyn Fn());
    // After the solid scene: their depth resets cost a tiled GPU (Quest) its
    // rejection of hidden surfaces for the rest of the pass. With the real
    // room in the frame they go first, so its depth doesn't hide them and its
    // grid lines draw over them.
    let real_room = inside.passthrough || inside.surface_grid.is_some() || inside.fused_room.is_some();
    let (before, after) = if real_room { (openings, None) } else { (None, openings) };
    if let Some(openings) = before {
        // Portal masks write world depth even when the room draws them first.
        if inside.close_up.as_ref().is_some_and(|close| {
            crate::close_up::slice_projection(&main_projection, close.near).is_some()
        }) {
            unsafe { gl.depth_range_f32(crate::close_up::DEPTH, 1.0) };
        }
        openings();
    }

    forward_pass(
        gl,
        shader_version,
        asset_cache.clone(),
        scene_context,
        &inside.scene,
        &inside.lights,
        &place.camera(camera),
        frame_time.clone(),
        debug_render_mode,
        shadow_of(inside),
        inside.fog.as_ref(),
        inside.drawn_skybox(),
        inside.drawn_sky_gradient(),
        inside.reflection_sky(),
        // The stand-in room, unless the shell composites the real feed.
        inside.passthrough && !scene_context.passthrough_composited(),
        inside.fog_cull_distance(),
        inside.drawn_stand_in_room(scene_context.passthrough_composited()),
        inside.surface_grid.as_ref().zip(environment_depth),
        place.room(inside.fused_room),
        // Only over the real room: elsewhere a hole shows the clear, not it.
        environment_depth
            .filter(|_| inside.room_occlusion && inside.passthrough && scene_context.passthrough_composited()),
        after,
        viewport.aspect(),
        viewport.height as f32,
        &place.camera(lod_camera),
        lod_projections_at(place).as_deref(),
        lod_view.map(|(_, _, projection_scale, _)| projection_scale),
        lod_view.map(|(_, _, _, viewport_height)| viewport_height),
        Some(&main_projection),
        None,
        inside.close_up.as_deref(),
        false,
        shell_encode,
    );

    render_sprite_layers(
        gl,
        shader_version,
        asset_cache,
        scene_context,
        frame,
        frame_time,
        viewport,
        sprite_cameras,
        shell_encode,
    );
}

/// Draws `over`'s scene, lit by its own lights, into the picture `camera` just
/// drew, behind what stands nearer there. For what a shell adds to a game's
/// picture; `over`'s own camera, sky, fog and layers are not used. A headset
/// passes the eye's `projection`; without one it is `camera`'s.
#[allow(clippy::too_many_arguments)]
pub fn render_over(
    gl: &glow::Context,
    shader_version: &str,
    asset_cache: Arc<AssetCache>,
    scene_context: &SceneContext,
    over: &Frame,
    close_up: Option<&crate::close_up::CloseUp>,
    camera: &Camera,
    projection: Option<&Matrix4<f32>>,
    frame_time: FrameTime,
    viewport: Viewport,
) {
    unsafe {
        gl.viewport(
            viewport.x as i32,
            viewport.y as i32,
            viewport.width as i32,
            viewport.height as i32,
        );
    }
    let sliced = close_up.is_some_and(|close| {
        let world = projection.copied().unwrap_or_else(|| camera.projection_matrix(viewport.aspect()));
        crate::close_up::slice_projection(&world, close.near).is_some()
    });
    if sliced {
        unsafe { gl.depth_range_f32(crate::close_up::DEPTH, 1.0) };
    }
    forward_pass(
        gl,
        shader_version,
        asset_cache,
        scene_context,
        &over.scene,
        &over.lights,
        camera,
        frame_time,
        DebugRenderMode::Default,
        None,
        None,
        None,
        None,
        over.reflection_sky(),
        false,
        None,
        None,
        None,
        None,
        None,
        None,
        viewport.aspect(),
        viewport.height as f32,
        camera,
        None,
        None,
        None,
        projection,
        None,
        None,
        false,
        scene_context.output_srgb_encode(),
    );
    if sliced {
        unsafe { gl.depth_range_f32(0.0, 1.0) };
    }
}

/// What a passthrough camera would see of `frame` on a shell without one:
/// the stand-in room (`Frame.withStandInRoom`, over the procedural room),
/// never the game's scene — from `camera` through `projection`, into the
/// bound `width`×`height` framebuffer, shader-encoded to sRGB.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_stand_in_view(
    gl: &glow::Context,
    shader_version: &str,
    asset_cache: Arc<AssetCache>,
    scene_context: &SceneContext,
    frame: &Frame,
    camera: &Camera,
    projection: &Matrix4<f32>,
    frame_time: FrameTime,
    width: u32,
    height: u32,
) {
    unsafe {
        gl.viewport(0, 0, width as i32, height as i32);
        gl.disable(glow::SCISSOR_TEST);
        let [r, g, b] = crate::frame::PASSTHROUGH_PLACEHOLDER;
        gl.clear_color(r, g, b, 1.0);
        gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
    }
    let nothing = Scene3D {
        obj: crate::SceneObject::Group(vec![]),
        xform: Matrix4::from_scale(1.0),
    };
    forward_pass(
        gl,
        shader_version,
        asset_cache,
        scene_context,
        &nothing,
        &frame.lights,
        camera,
        frame_time,
        DebugRenderMode::Default,
        None,
        None,
        None,
        None,
        frame.reflection_sky(),
        true,
        None,
        frame.stand_in_room.as_deref(),
        None,
        None,
        None,
        None,
        width as f32 / height as f32,
        height as f32,
        camera,
        // Terrain LOD and culling follow this camera, not the game's.
        Some(&[projection * camera.view_matrix()]),
        Some(projection.y.y.abs()),
        Some(height as f32),
        Some(projection),
        None,
        None,
        false,
        true,
    );
}

/// Draw the frame's ordered 2D layers after its 3D pass. Sprite scenes reuse
/// the shared quad/material/asset path, but get an orthographic camera and
/// explicit alpha blending with no depth test. Group list order is therefore
/// painter's order: later sprites appear on top.
#[allow(clippy::too_many_arguments)]
fn render_sprite_layers(
    gl: &glow::Context,
    shader_version: &str,
    asset_cache: Arc<AssetCache>,
    scene_context: &SceneContext,
    frame: &Frame,
    frame_time: FrameTime,
    viewport: Viewport,
    camera_overrides: Option<&[Camera2D]>,
    // Renderer-derived (see `render_frame_inner`): whether this pass's target
    // needs the shader epilogue's sRGB encode.
    output_srgb_encode: bool,
) {
    if frame.sprite_layers.is_empty() {
        return;
    }

    unsafe {
        gl.disable(glow::DEPTH_TEST);
        gl.enable(glow::BLEND);
        // Straight-alpha RGB over, while destination alpha uses the standard
        // source-over equation. Applying SRC_ALPHA to the alpha channel too
        // would square edge alpha and leave captures/render targets translucent.
        gl.blend_func_separate(
            glow::SRC_ALPHA,
            glow::ONE_MINUS_SRC_ALPHA,
            glow::ONE,
            glow::ONE_MINUS_SRC_ALPHA,
        );
    }

    for (index, layer) in frame.sprite_layers.iter().enumerate() {
        let camera_2d = camera_overrides
            .and_then(|cameras| cameras.get(index))
            .unwrap_or(&layer.camera);
        let fitted = camera_2d.fitted_viewport(viewport);
        unsafe {
            gl.viewport(
                fitted.x as i32,
                fitted.y as i32,
                fitted.width as i32,
                fitted.height as i32,
            );
            gl.scissor(
                fitted.x as i32,
                fitted.y as i32,
                fitted.width as i32,
                fitted.height as i32,
            );
        }
        let camera = camera_2d.render_camera();
        let projection = camera_2d.projection_matrix();
        forward_pass(
            gl,
            shader_version,
            asset_cache.clone(),
            scene_context,
            &layer.scene,
            &[],
            &camera,
            frame_time.clone(),
            DebugRenderMode::Default,
            None,
            None,
            None,
            None,
            ([0.0; 3], [0.0; 3]),
            false,
            None,
            None,
            None,
            None,
            None,
            None,
            fitted.aspect(),
            fitted.height as f32,
            &camera,
            None,
            None,
            None,
            Some(&projection),
            None,
            // The sprite pass already blends (straight alpha over) — a
            // translucent sprite material must not switch that back off.
            None,
            true,
            output_srgb_encode,
        );
    }

    unsafe {
        // Later shell overlays (notably physics debug lines) inherit the frame
        // viewport/scissor, so do not leak the last layer's aspect-fit box.
        gl.viewport(
            viewport.x as i32,
            viewport.y as i32,
            viewport.width as i32,
            viewport.height as i32,
        );
        gl.scissor(
            viewport.x as i32,
            viewport.y as i32,
            viewport.width as i32,
            viewport.height as i32,
        );
        gl.disable(glow::BLEND);
        gl.enable(glow::DEPTH_TEST);
    }
}

/// Render K `Frame`s into K offscreen targets and composite them onto the bound
/// framebuffer as a weighted average — the screen-space compositor (T5, the
/// foundation for fork+overlay, docs/time-travel.md).
///
/// Each frame renders through the same shadow + forward path as a normal frame
/// AT ITS OWN paired [`FrameTime`], into its own full-viewport-sized RGBA8
/// target (keyed `__composite_{i}`, reused across frames), then
/// `SceneContext::draw_composite` sums them in-shader. Per-frame time is what
/// lets render-time animation (the skinned-skeleton pose, sampled from the
/// render pass's `tts`) advance across the composite instead of freezing every
/// input at one pose. The composite lands in the default framebuffer
/// *after* the forward work and before any UI overlay, so it shows up in
/// `--capture-frame` PNGs.
///
/// Inputs beyond `MAX_COMPOSITE` are dropped; `weights` is truncated/normalized
/// to the retained count (so equal weights average). Nested render targets inside
/// an input frame are ignored — the compositor renders each frame's main scene
/// only (fork frames are plain scenes).
pub fn render_composited_frames(
    gl: &glow::Context,
    shader_version: &str,
    asset_cache: Arc<AssetCache>,
    scene_context: &SceneContext,
    shadow_map: &ShadowMap,
    frames: &[(Frame, FrameTime)],
    weights: &[f32],
    viewport: Viewport,
    debug_render_mode: DebugRenderMode,
) {
    render_composited_frames_with_view(
        gl,
        shader_version,
        asset_cache,
        scene_context,
        shadow_map,
        frames,
        weights,
        None,
        None,
        viewport,
        debug_render_mode,
    );
}

/// Composite frames through one shell-owned observer view while keeping every
/// frame's authored camera as its terrain/culling camera. This is the debug
/// camera seam: moving the observer exposes what the real camera culled,
/// without changing render-target/portal passes or recorded frames.
#[allow(clippy::too_many_arguments)]
pub fn render_composited_frames_with_view(
    gl: &glow::Context,
    shader_version: &str,
    asset_cache: Arc<AssetCache>,
    scene_context: &SceneContext,
    shadow_map: &ShadowMap,
    frames: &[(Frame, FrameTime)],
    weights: &[f32],
    camera: Option<&Camera>,
    sprite_cameras: Option<&[Camera2D]>,
    viewport: Viewport,
    debug_render_mode: DebugRenderMode,
) {
    use crate::composite::{normalize_weights, MAX_COMPOSITE};
    use crate::render_target::RenderTargetDescriptor;

    let n = frames.len().min(weights.len()).min(MAX_COMPOSITE);
    if n == 0 {
        return;
    }
    let weights = normalize_weights(&weights[..n]);
    scene_context.begin_frame(gl, None);

    // The caller's render target, restored after every offscreen pass below
    // (captured before any buffer allocation can reset the binding).
    let previous_fbo = ambient_framebuffer(gl);

    // 1. Render each input frame into its own full-viewport offscreen target,
    //    at its own frame time.
    let mut textures: Vec<glow::Texture> = Vec::with_capacity(n);
    for (i, (frame, frame_time)) in frames[..n].iter().enumerate() {
        let id = format!("__composite_{i}");
        let clear = frame.resolved_clear_color();
        let desc = RenderTargetDescriptor {
            id: id.clone(),
            width: viewport.width,
            height: viewport.height,
        };
        scene_context.ensure_render_target(gl, &desc, clear);

        let shadow = shadow_pass(
            gl,
            shader_version,
            asset_cache.clone(),
            frame_time.clone(),
            &frame.lights,
            &frame.scene,
            scene_context,
            shadow_map,
        );

        let (fbo, width, height) = scene_context
            .render_target_write(&id)
            .expect("composite render target was just ensured");
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.viewport(0, 0, width as i32, height as i32);
            gl.disable(glow::SCISSOR_TEST);
            // sRGB attachment: decode the authored clear; hardware re-encodes.
            let [r, g, b] = crate::color_space::srgb_to_linear3(clear);
            gl.clear_color(r, g, b, 1.0);
            crate::color_space::set_srgb_write(gl, true);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
        }
        forward_pass(
            gl,
            shader_version,
            asset_cache.clone(),
            scene_context,
            &frame.scene,
            &frame.lights,
            camera.unwrap_or(&frame.camera),
            frame_time.clone(),
            debug_render_mode,
            shadow,
            frame.fog.as_ref(),
            frame.drawn_skybox(),
            frame.drawn_sky_gradient(),
            frame.reflection_sky(),
            frame.passthrough,
            frame.fog_cull_distance(),
            frame.drawn_stand_in_room(false),
            None,
            None,
            None,
            None,
            width as f32 / height as f32,
            height as f32,
            &frame.camera,
            None,
            None,
            None,
            None,
            None,
            frame.close_up.as_deref(),
            false,
            // Composite inputs render into sRGB attachments — hardware encode.
            false,
        );
        render_sprite_layers(
            gl,
            shader_version,
            asset_cache.clone(),
            scene_context,
            frame,
            frame_time.clone(),
            Viewport::new(width, height),
            sprite_cameras.filter(|cameras| cameras.len() == frame.sprite_layers.len()),
            false,
        );
        crate::color_space::set_srgb_write(gl, false);
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, previous_fbo);
        }
        scene_context.finish_render_target_write(gl, &id);
        textures.push(
            scene_context
                .render_target_read_texture(&id)
                .expect("composite render target just written"),
        );
    }

    // 2. Composite the targets onto the bound (default) framebuffer, clipped to
    //    the viewport pane (so it composes with any surrounding shell chrome).
    unsafe {
        gl.viewport(
            viewport.x as i32,
            viewport.y as i32,
            viewport.width as i32,
            viewport.height as i32,
        );
        gl.scissor(
            viewport.x as i32,
            viewport.y as i32,
            viewport.width as i32,
            viewport.height as i32,
        );
        gl.enable(glow::SCISSOR_TEST);
        gl.clear_color(0.0, 0.0, 0.0, 1.0);
        gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
    }
    scene_context.draw_composite(
        gl,
        shader_version,
        &textures,
        &weights,
        scene_context.output_srgb_encode(),
    );
}

/// Shadow pass: render `scene` into `shadow_map` from the first shadow-casting
/// light (directional or spot), before a forward pass. Skinned casters come for
/// free via the shared depth pass in `Scene3D::render`. Ends with the default
/// framebuffer bound.
#[allow(clippy::too_many_arguments)]
fn shadow_pass(
    gl: &glow::Context,
    shader_version: &str,
    asset_cache: Arc<AssetCache>,
    frame_time: FrameTime,
    lights: &[Light],
    scene: &Scene3D,
    scene_context: &SceneContext,
    shadow_map: &ShadowMap,
) -> Option<ShadowUniforms> {
    // Whatever this pass draws replaces the cached main-pass map.
    scene_context.main_shadow.set(None);
    // The light's view has no other eye.
    let other_eye = scene_context.other_eye();
    scene_context.set_other_eye(None);
    let shadow = lights
        .iter()
        .enumerate()
        .find_map(|(i, l)| shadow::light_space_matrix(l).map(|m| (i, m)))
        .map(|(light_index, light_space_matrix)| {
            shadow::render_shadow_pass(
                gl,
                shader_version,
                asset_cache,
                frame_time,
                lights,
                scene,
                scene_context,
                shadow_map,
                light_space_matrix,
            );
            ShadowUniforms {
                depth_texture: shadow_map.depth_texture,
                light_space_matrix,
                light_index: light_index as i32,
            }
        });
    scene_context.set_other_eye(other_eye);
    shadow
}

/// The framebuffer currently bound — captured before an offscreen section and
/// restored after it (the shadow-pass rule): XR shells render into per-eye
/// swapchain FBOs, so resetting to the default would send the rest of the
/// frame into an invisible pbuffer. Reconstructing the key from the GL query
/// is native-only (glow's web backend uses opaque slotmap keys); on wasm the
/// canvas default framebuffer IS the target, so `None` is exact there.
pub(crate) fn ambient_framebuffer(gl: &glow::Context) -> Option<glow::Framebuffer> {
    #[cfg(not(target_arch = "wasm32"))]
    unsafe {
        std::num::NonZeroU32::new(gl.get_parameter_i32(glow::DRAW_FRAMEBUFFER_BINDING) as u32)
            .map(glow::NativeFramebuffer)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = gl;
        None
    }
}

/// Turn on the constant-alpha over-blend with depth writes off — the state both
/// translucency passes want: [`transparent_pass`] (per-node alpha from
/// `Scene.opacity`) and the `DebugRenderMode::Transparent` recipe below (one
/// constant for the whole scene). The alpha itself comes from `glBlendColor`,
/// which each caller programs, and the destination alpha uses straight
/// source-over so captures and render targets stay opaque.
///
/// Over a composited passthrough feed (`transparent_destination`) the alpha
/// channel composes with the same constant instead, so a translucent subtree
/// over the transparent clear stays translucent rather than going opaque.
///
/// # Safety
/// The caller must hold a current GL context.
unsafe fn begin_constant_alpha_blend(gl: &glow::Context, transparent_destination: bool) {
    gl.enable(glow::BLEND);
    gl.blend_equation(glow::FUNC_ADD);
    let (alpha_src, alpha_dst) = if transparent_destination {
        (glow::CONSTANT_ALPHA, glow::ONE_MINUS_CONSTANT_ALPHA)
    } else {
        (glow::ONE, glow::ONE_MINUS_SRC_ALPHA)
    };
    gl.blend_func_separate(
        glow::CONSTANT_ALPHA,
        glow::ONE_MINUS_CONSTANT_ALPHA,
        alpha_src,
        alpha_dst,
    );
    gl.depth_mask(false);
}

/// Undo [`begin_constant_alpha_blend`]: blending off, depth writes back on, and
/// the blend constant returned to opaque so no later pass inherits a stale one.
///
/// # Safety
/// The caller must hold a current GL context.
unsafe fn end_constant_alpha_blend(gl: &glow::Context) {
    gl.disable(glow::BLEND);
    // Put the factors back to plain source-over as well. Every site that
    // enables BLEND today programs its own first, so this is belt-and-braces —
    // but leaving CONSTANT_ALPHA armed is a trap for the next one that assumes
    // the default, and the constant itself must not leak either.
    gl.blend_func_separate(
        glow::SRC_ALPHA,
        glow::ONE_MINUS_SRC_ALPHA,
        glow::ONE,
        glow::ONE_MINUS_SRC_ALPHA,
    );
    gl.blend_color(0.0, 0.0, 0.0, 1.0);
    gl.depth_mask(true);
}

/// Forward pass: `Scene3D::render` from `camera` with `lights` + the shadow map
/// into whatever framebuffer/viewport the caller bound and cleared.
#[allow(clippy::too_many_arguments)]
fn forward_pass(
    gl: &glow::Context,
    shader_version: &str,
    asset_cache: Arc<AssetCache>,
    scene_context: &SceneContext,
    scene: &Scene3D,
    lights: &[Light],
    camera: &Camera,
    frame_time: FrameTime,
    debug_render_mode: DebugRenderMode,
    shadow: Option<ShadowUniforms>,
    fog: Option<&crate::fog::Fog>,
    skybox: Option<&crate::skybox::SkyboxDescription>,
    // `Frame::drawn_sky_gradient`: (horizon, zenith).
    sky_gradient: Option<([f32; 3], [f32; 3])>,
    // `Frame::reflection_sky`: what `Scene.reflection` reflects.
    reflection_sky: ([f32; 3], [f32; 3]),
    // Draw the stand-in room (`crate::passthrough_room`) instead of a skybox.
    passthrough_room: bool,
    // `Frame::fog_cull_distance` of the frame this pass draws.
    fog_cull_distance: Option<f32>,
    // The frame's stand-in room geometry, drawn before the scene.
    stand_in_room: Option<&Scene3D>,
    // `Frame.withSurfaceGrid` over this pass's environment depth, drawn
    // between the room and the scene.
    surface_grid: Option<(
        &crate::surface_grid::SurfaceGrid,
        crate::environment_depth::EnvironmentDepthView,
    )>,
    // `Frame.withFusedRoom`: the fused room's mesh with this grid's lines,
    // drawn after the surface grid.
    fused_room: Option<crate::surface_grid::SurfaceGrid>,
    // `Frame.withRoomOcclusion` over this pass's environment depth: written
    // into the depth buffer before the scene, so the room hides what's behind.
    room_occlusion: Option<crate::environment_depth::EnvironmentDepthView>,
    // Draws what is seen through openings (`crate::portal`), once the solid
    // scene is down and before the sky gradient and what blends over them both
    // (but for the extrapolation preview's ghosts, which blend in the walk).
    openings: Option<&dyn Fn()>,
    aspect: f32,
    viewport_height: f32,
    lod_camera: &Camera,
    lod_view_projections: Option<&[Matrix4<f32>]>,
    lod_projection_scale: Option<f32>,
    lod_viewport_height: Option<f32>,
    projection_matrix: Option<&Matrix4<f32>>,
    // `projection_matrix` with its near plane on the opening this pass draws
    // through (`crate::portal`): the scene's, but not the sky's.
    clipped_projection: Option<&Matrix4<f32>>,
    // `Frame::close_up`, for the main view.
    close_up: Option<&crate::close_up::CloseUp>,
    // True when the CALLER has already enabled GL blending for this pass (the
    // 2D sprite pass). See `RenderContext::pass_blends`.
    caller_blends: bool,
    // Renderer-derived (see `render_frame_inner`): whether this pass's target
    // needs the shader epilogue's sRGB encode.
    output_srgb_encode: bool,
) {
    let other_eye = scene_context.other_eye();
    let shader_version = match other_eye {
        Some(other_eye) => {
            scene_context.bind_other_eye(gl, &other_eye);
            crate::multiview::SHADER_VERSION
        }
        None => shader_version,
    };
    let default_lod_projection = lod_camera.projection_matrix(aspect);
    let mut terrain_frusta = [Matrix4::from_scale(1.0); 2];
    let supplied_frusta = lod_view_projections.unwrap_or(&[]);
    let lod_frustum_count = supplied_frusta.len().clamp(1, terrain_frusta.len());
    if supplied_frusta.is_empty() {
        terrain_frusta[0] = default_lod_projection * lod_camera.view_matrix();
    } else {
        terrain_frusta[..lod_frustum_count].copy_from_slice(&supplied_frusta[..lod_frustum_count]);
    }
    // The forward pass may need TWO contexts (opaque, then transparent), which
    // differ only in how they treat blending and `Scene.opacity`. Everything
    // else is frame-constant, so build them from one recipe.
    // The normals/tangents views draw terrain unfogged, so culling by fog
    // would cut away visible surface there.
    let surfaces_only = matches!(debug_render_mode, DebugRenderMode::Normals | DebugRenderMode::Tangents);
    let fog_cull_distance = fog_cull_distance.filter(|_| !surfaces_only);
    // A blend pass fogs toward its identity, so a far pane fades to nothing:
    // white for multiply, black for additive.
    let multiply_fog = fog.map(|fog| fog.with_color([1.0; 3]));
    let additive_fog = fog.map(crate::fog::Fog::without_color);
    let make_context = |pass_blends: bool,
                        opacity_stage: OpacityStage,
                        blend_stage: Option<BlendMode>| RenderContext {
        gl,
        shader_version,
        output_srgb_encode,
        asset_cache: asset_cache.clone(),
        frame_time,
        debug_render_mode,
        lights,
        render_pass: RenderPass::Forward,
        pass_blends,
        blend_active: std::cell::Cell::new(false),
        // The pass-level mode: the sprite pass blends by source alpha; the
        // transparent pass's constant-alpha blend wants opaque fragments.
        // Translucent material subtrees switch to BLEND via `blend_active`.
        pass_alpha: if caller_blends {
            crate::color_space::OutputAlpha::Blend
        } else {
            crate::color_space::OutputAlpha::Opaque
        },
        opacity_stage,
        opacity: std::cell::Cell::new(1.0),
        shadow,
        fog: match blend_stage {
            None => fog,
            Some(BlendMode::Multiply) => multiply_fog.as_ref(),
            Some(BlendMode::Additive) => additive_fog.as_ref(),
        },
        sky_gradient: sky_gradient.filter(|_| blend_stage.is_none()),
        camera_pos: cgmath::Vector3::new(camera.eye[0], camera.eye[1], camera.eye[2]),
        lod_camera_pos: cgmath::Vector3::new(
            lod_camera.eye[0],
            lod_camera.eye[1],
            lod_camera.eye[2],
        ),
        lod_view_projections: terrain_frusta,
        lod_frustum_count,
        lod_projection_scale: lod_projection_scale
            .unwrap_or_else(|| default_lod_projection.y.y.abs()),
        viewport_height: lod_viewport_height.unwrap_or(viewport_height),
        lod_fog: fog.filter(|_| skybox.is_none()),
        both_eyes: other_eye.is_some(),
        pass_serial: crate::next_pass_serial(),
        fog_cull_distance,
        shadow_casters: false,
        shadow_off: std::cell::Cell::new(false),
        blend_stage,
        blend_inside: std::cell::Cell::new(false),
        reflection_sky,
    };

    // The transparent debug material deliberately reuses authored shading.
    // Populate depth first, then blend only the nearest surface: blending every
    // backface and overlapping triangle would make dense meshes nearly opaque.
    // Clearing depth afterward keeps collider/frustum lines visible through
    // the scene without cloning every shader just to multiply its alpha.
    let transparent_debug = debug_render_mode == DebugRenderMode::Transparent;
    // The transparent-debug pass owns the blend state for the whole scene
    // (constant alpha); the 2D sprite pass owns it too. Leave both alone —
    // including their `Scene.opacity` handling, which becomes a no-op modifier
    // rather than a second, conflicting blend configuration.
    let pass_blends = caller_blends || transparent_debug;
    let render_context = make_context(
        pass_blends,
        if pass_blends {
            OpacityStage::Ignore
        } else {
            OpacityStage::Defer
        },
        None,
    );

    // The game supplies the camera; derive its ordinary projection from the
    // aspect unless a platform shell (XR) supplied an exact projection.
    let world_matrix = Matrix4::identity();
    let view_matrix = camera.view_matrix();
    let projection_matrix = projection_matrix
        .copied()
        .unwrap_or_else(|| camera.projection_matrix(aspect));

    let sky_projection = projection_matrix;
    let projection_matrix = clipped_projection.copied().unwrap_or(projection_matrix);

    // Reserve the front of the depth buffer even where the slice only blends.
    let slice = close_up.filter(|_| !transparent_debug).and_then(|close| {
        let projection = crate::close_up::slice_projection(&projection_matrix, close.near)?;
        Some((&close.scene, projection))
    });
    if slice.is_some() {
        unsafe { gl.depth_range_f32(crate::close_up::DEPTH, 1.0) };
    }

    // The skybox draws first, behind everything (it writes no depth); fog
    // does not apply to it — the sky IS the horizon.
    if passthrough_room {
        scene_context.draw_passthrough_room(
            &render_context,
            &projection_matrix,
            &view_matrix,
            camera.eye,
        );
    } else if let Some(desc) = skybox {
        scene_context.draw_skybox(&render_context, desc, &sky_projection, &view_matrix);
    }

    if let Some(depth) = room_occlusion {
        scene_context.draw_room_occlusion(
            &render_context,
            depth,
            &(projection_matrix * view_matrix),
            camera.eye,
        );
    }

    // Root material for nodes that don't set their own (scenes typically override
    // per-node); initialized against this frame's context.
    let mut root_material = BasicMaterial::create();
    root_material.initialize(&render_context);

    // The surface grid blends with its own state, so the transparent-debug
    // recipe (which owns blending for the whole scene) draws without it.
    // Blend materials the opaque walk reaches, for the blend passes.
    let blends = crate::scene3d::BlendQueue::default();
    // Text a previous pass queued but did not draw, and its colour/facing.
    scene_context.discard_texts();
    let render_scene = |with_grid: bool| {
        if let Some(room) = stand_in_room {
            room.render_queueing_blends(
                &render_context,
                scene_context,
                &world_matrix,
                &projection_matrix,
                &view_matrix,
                &root_material,
                &blends,
            );
        }
        if let Some((grid, depth)) = surface_grid.filter(|_| with_grid) {
            scene_context.draw_surface_grid(
                &render_context,
                grid,
                depth,
                &(projection_matrix * view_matrix),
                camera.eye,
            );
        }
        if let Some(grid) = fused_room.filter(|_| with_grid) {
            scene_context.draw_fused_room(
                &render_context,
                grid,
                &projection_matrix,
                &view_matrix,
                stand_in_room.is_some(),
            );
        }
        scene.render_queueing_blends(
            &render_context,
            scene_context,
            &world_matrix,
            &projection_matrix,
            &view_matrix,
            &root_material,
            &blends,
        );
    };

    // The sky gradient fills only what the opaque scene left at the far
    // depth, so covered pixels never shade it. The transparent-debug recipe
    // draws it first instead, like a skybox, since its blend reads the
    // background.
    let draw_sky = || {
        if let Some((horizon, zenith)) = sky_gradient {
            scene_context.draw_sky_gradient(
                &render_context,
                horizon,
                zenith,
                &sky_projection,
                &view_matrix,
            );
        }
    };

    if transparent_debug {
        draw_sky();
        unsafe {
            gl.disable(glow::BLEND);
            gl.color_mask(false, false, false, false);
            gl.depth_mask(true);
        }
        render_scene(false);
        unsafe {
            gl.color_mask(true, true, true, true);
            gl.depth_func(glow::EQUAL);
            begin_constant_alpha_blend(gl, scene_context.passthrough_composited());
            gl.blend_color(0.0, 0.0, 0.0, TRANSPARENT_DEBUG_ALPHA);
        }
        render_scene(false);
        // The recipe shows surfaces; text would only cover them.
        scene_context.discard_texts();
        unsafe {
            end_constant_alpha_blend(gl);
            gl.depth_func(glow::LESS);
            gl.clear(glow::DEPTH_BUFFER_BIT);
        }
    } else {
        render_scene(true);
        if let Some(openings) = openings {
            // Each is a pass of its own: it would drop the text queued here.
            let texts = scene_context.take_texts();
            openings();
            scene_context.queue_texts(texts);
        }
        draw_sky();
        // The normals/tangents views show surfaces only.
        if !pass_blends && !surfaces_only {
            blend_passes(
                gl,
                scene_context,
                &blends,
                &make_context,
                &projection_matrix,
                &view_matrix,
            );
        }
        for root in stand_in_room.into_iter().chain([scene]) {
            transparent_pass(
                gl,
                scene_context,
                root,
                &make_context,
                &world_matrix,
                &projection_matrix,
                &view_matrix,
                pass_blends,
            );
        }
        // `Scene.text`: one blended batch over everything, depth-tested.
        if surfaces_only {
            scene_context.discard_texts();
        } else {
            scene_context.draw_texts(&render_context, &projection_matrix, &view_matrix);
        }
        if let Some((close, projection)) = slice {
            // The world frustum excludes this slice. Cull its terrain against
            // the projection actually used by the close-up shaders.
            let make_context = |blend, opacity, stage| RenderContext {
                lod_view_projections: [projection * view_matrix; 2],
                lod_frustum_count: 1,
                ..make_context(blend, opacity, stage)
            };
            let context = make_context(pass_blends, render_context.opacity_stage, None);
            let mut root_material = BasicMaterial::create();
            root_material.initialize(&context);
            let blends = crate::scene3d::BlendQueue::default();
            unsafe { gl.depth_range_f32(0.0, crate::close_up::DEPTH) };
            close.render_queueing_blends(
                &context,
                scene_context,
                &world_matrix,
                &projection,
                &view_matrix,
                &root_material,
                &blends,
            );
            if !pass_blends && !surfaces_only {
                blend_passes(gl, scene_context, &blends, &make_context, &projection, &view_matrix);
            }
            transparent_pass(
                gl,
                scene_context,
                close,
                &make_context,
                &world_matrix,
                &projection,
                &view_matrix,
                pass_blends,
            );
            if surfaces_only {
                scene_context.discard_texts();
            } else {
                scene_context.draw_texts(&context, &projection, &view_matrix);
            }
            unsafe { gl.depth_range_f32(0.0, 1.0) };
        }
    }
}

/// Draw the blend materials the opaque walk queued: every multiply, then
/// every additive, each in scene order. Both equations commute, so no sort:
/// depth test on, depth writes off, so they never hide each other. Fog fades
/// each toward its identity (the context's recoloured fog). The alpha channel
/// keeps what is there. Costs nothing when the queue is empty.
fn blend_passes<'a>(
    gl: &glow::Context,
    scene_context: &SceneContext,
    blends: &crate::scene3d::BlendQueue<'_>,
    make_context: &dyn Fn(bool, OpacityStage, Option<BlendMode>) -> RenderContext<'a>,
    projection_matrix: &Matrix4<f32>,
    view_matrix: &Matrix4<f32>,
) {
    let mut drew = false;
    for mode in crate::scene3d::BLEND_MODES {
        if !blends.has(mode) {
            continue;
        }
        drew = true;
        // `pass_blends`: this pass owns the blend state. `Scene.opacity`
        // subtrees are deferred, so a blend material under one (inside an
        // expanded template too) draws nothing, as it does elsewhere.
        let context = make_context(true, OpacityStage::Defer, Some(mode));
        let mut root_material = BasicMaterial::create();
        root_material.initialize(&context);
        unsafe {
            gl.enable(glow::BLEND);
            gl.blend_equation(glow::FUNC_ADD);
            match mode {
                BlendMode::Multiply => {
                    gl.blend_func_separate(glow::DST_COLOR, glow::ZERO, glow::ZERO, glow::ONE)
                }
                BlendMode::Additive => {
                    gl.blend_func_separate(glow::ONE, glow::ONE, glow::ZERO, glow::ONE)
                }
            }
            gl.depth_mask(false);
        }
        blends.draw(
            mode,
            &context,
            scene_context,
            projection_matrix,
            view_matrix,
            &root_material,
        );
    }
    if drew {
        unsafe {
            end_constant_alpha_blend(gl);
        }
    }
}

/// Draw the frame's `Scene.opacity` subtrees, back-to-front, after the opaque
/// forward walk.
///
/// State: depth TEST on (translucent surfaces are hidden by opaque geometry in
/// front of them), depth WRITE off (they don't occlude each other or later
/// draws), constant-alpha blending programmed per node by
/// [`SceneObject::Opacity`](crate::scene3d::SceneObject::Opacity) — so the alpha
/// applies to any material, textured or lit, with no shader variants.
///
/// Sorting is per outermost `Scene.opacity` node, by the VIEW-SPACE depth of
/// its [`Scene3D::leaf_centroid`]; see [`TransparentDraw`] for what that
/// granularity does and does not fix.
///
/// COST WHEN UNUSED: one short-circuiting `has_opacity()` bool walk, no
/// allocation, no GL calls. A scene that never calls `Scene.opacity` renders
/// exactly the draw calls it did before.
#[allow(clippy::too_many_arguments)]
fn transparent_pass<'a>(
    gl: &glow::Context,
    scene_context: &SceneContext,
    scene: &'a Scene3D,
    make_context: &dyn Fn(bool, OpacityStage, Option<BlendMode>) -> RenderContext<'a>,
    world_matrix: &Matrix4<f32>,
    projection_matrix: &Matrix4<f32>,
    view_matrix: &Matrix4<f32>,
    pass_blends: bool,
) {
    if pass_blends || !scene.has_opacity() {
        return;
    }

    let mut draws: Vec<TransparentDraw<'a>> = Vec::new();
    scene.collect_transparent(world_matrix, None, &mut draws);

    crate::scene3d::sort_back_to_front(&mut draws, view_matrix);

    // `pass_blends: true` — this pass owns the blend state, so a translucent
    // runtime overlay nested inside must not switch it back off on the way out.
    let context = make_context(true, OpacityStage::Draw, None);
    let mut root_material = BasicMaterial::create();
    root_material.initialize(&context);

    unsafe {
        begin_constant_alpha_blend(gl, scene_context.passthrough_composited());
    }

    for draw in &draws {
        let material = draw
            .material
            .map(|description| description.get(&context, scene_context));
        // Text under the deferred node takes the colour and facing around it.
        let outer = scene_context.replace_text_state(draw.text);
        Scene3D::render(
            draw.node,
            &context,
            scene_context,
            &draw.parent_world,
            projection_matrix,
            view_matrix,
            material.as_ref().unwrap_or(&root_material),
        );
        scene_context.replace_text_state(outer);
    }

    unsafe {
        end_constant_alpha_blend(gl);
    }
}

/// Draw a batch of colored world-space line segments over the current
/// framebuffer — the physics wireframe overlay (`--debug-render physics`,
/// lines from `physics::World::debug_lines`). Against an ordinary frame the
/// lines use its depth buffer, so wireframes sit *on* their bodies instead of
/// x-raying through the scene. A screen-space composite has no retained scene
/// depth; there the same diagnostic lines are intentionally drawn unoccluded
/// over the composite.
///
/// Debug-only path: the shader and buffers are built and torn down per call,
/// matching the crate's per-frame material style — simplicity over premature
/// caching for a diagnostic overlay.
///
/// Precondition: call immediately after `render_frame` or
/// `render_composited_frames_with_view` with the same camera/viewport — the GL
/// viewport and scissor are inherited from it (the `viewport` parameter is
/// used for the aspect ratio only), which is what clips the overlay to the
/// right pane in stereo/multi-pane layouts.
pub fn render_debug_lines(
    gl: &glow::Context,
    shader_version: &str,
    // The shell's `SceneContext::output_srgb_encode()`: debug lines draw into
    // the caller framebuffer, right after the main pass.
    output_srgb_encode: bool,
    camera: &Camera,
    viewport: Viewport,
    lines: &[crate::physics::DebugLine],
    close_up: Option<&crate::close_up::CloseUp>,
) {
    if lines.is_empty() {
        return;
    }

    // Interleave [pos.xyz, color.rgba] per vertex, two vertices per line.
    // Authored colors decode to linear at this (vertex-upload) boundary; the
    // fragment shader's epilogue encodes back per the shell's declared
    // surface, so lines render the authored color on every target.
    let mut vertices: Vec<f32> = Vec::with_capacity(lines.len() * 14);
    for line in lines {
        for p in [line.a, line.b] {
            vertices.extend_from_slice(&p);
            let [r, g, b] =
                crate::color_space::srgb_to_linear3([line.color[0], line.color[1], line.color[2]]);
            vertices.extend_from_slice(&[r, g, b, line.color[3]]);
        }
    }

    let view_projection: Matrix4<f32> =
        camera.projection_matrix(viewport.aspect()) * camera.view_matrix();

    unsafe {
        let program = gl.create_program().expect("create debug line program");
        let sources = [
            (
                glow::VERTEX_SHADER,
                format!(
                    "{shader_version}\n\
                     layout(location = 0) in vec3 a_pos;\n\
                     layout(location = 1) in vec4 a_color;\n\
                     uniform mat4 u_view_projection;\n\
                     out vec4 v_color;\n\
                     void main() {{\n\
                         v_color = a_color;\n\
                         gl_Position = u_view_projection * vec4(a_pos, 1.0);\n\
                     }}"
                ),
            ),
            (
                glow::FRAGMENT_SHADER,
                format!(
                    "{shader_version}\n\
                     precision mediump float;\n\
                     {encode_glsl}\n\
                     in vec4 v_color;\n\
                     out vec4 frag_color;\n\
                     void main() {{ frag_color = functorOutput(v_color); }}",
                    encode_glsl = crate::color_space::OUTPUT_ENCODE_GLSL,
                ),
            ),
        ];
        let mut shaders = Vec::new();
        for (kind, source) in sources {
            let shader = gl.create_shader(kind).expect("create debug line shader");
            gl.shader_source(shader, &source);
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                panic!(
                    "debug line shader failed to compile: {}",
                    gl.get_shader_info_log(shader)
                );
            }
            gl.attach_shader(program, shader);
            shaders.push(shader);
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            panic!(
                "debug line program failed to link: {}",
                gl.get_program_info_log(program)
            );
        }
        for shader in shaders {
            gl.detach_shader(program, shader);
            gl.delete_shader(shader);
        }

        gl.use_program(Some(program));
        // Same matrix→slice idiom as `shader_program::set_uniform_matrix4`.
        let mvp = cgmath::conv::array4x4(view_projection);
        let mvp_raw = core::slice::from_raw_parts(mvp.as_ptr() as *const f32, 16);
        gl.uniform_matrix_4_f32_slice(
            gl.get_uniform_location(program, "u_view_projection")
                .as_ref(),
            false,
            mvp_raw,
        );
        gl.uniform_1_i32(
            gl.get_uniform_location(program, "uOutputFlags").as_ref(),
            crate::color_space::output_flags(
                output_srgb_encode,
                crate::color_space::OutputAlpha::Opaque,
            ),
        );

        let counters = crate::gpu_counters::gpu_counters();
        let vao = gl.create_vertex_array().expect("create debug line vao");
        counters.vao_created();
        gl.bind_vertex_array(Some(vao));
        let vbo = gl.create_buffer().expect("create debug line vbo");
        counters.buffer_created();
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        // Same raw-bytes view the mesh upload path uses (indexed_mesh.rs).
        let vertices_u8: &[u8] = core::slice::from_raw_parts(
            vertices.as_ptr() as *const u8,
            std::mem::size_of_val(vertices.as_slice()),
        );
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, vertices_u8, glow::STREAM_DRAW);
        counters.uploaded(vertices_u8.len());
        let stride = (7 * std::mem::size_of::<f32>()) as i32;
        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, stride, 0);
        gl.enable_vertex_attrib_array(1);
        gl.vertex_attrib_pointer_f32(1, 4, glow::FLOAT, false, stride, 3 * 4);

        // Wireframes lie exactly ON collider surfaces, so with LESS half their
        // pixels lose the depth test to the coincident face (z-fighting).
        // LEQUAL lets equal-depth line pixels win; restore LESS after.
        gl.depth_func(glow::LEQUAL);
        let sliced = close_up.is_some_and(|close| {
            crate::close_up::slice_projection(&camera.projection_matrix(viewport.aspect()), close.near).is_some()
        });
        if sliced {
            gl.depth_range_f32(crate::close_up::DEPTH, 1.0);
        }
        gl.draw_arrays(glow::LINES, 0, (vertices.len() / 7) as i32);
        if sliced {
            gl.depth_range_f32(0.0, 1.0);
        }
        gl.depth_func(glow::LESS);

        gl.bind_vertex_array(None);
        gl.bind_buffer(glow::ARRAY_BUFFER, None);
        gl.use_program(None);
        gl.delete_buffer(vbo);
        counters.buffer_deleted();
        gl.delete_vertex_array(vao);
        counters.vao_deleted();
        gl.delete_program(program);
    }
}
