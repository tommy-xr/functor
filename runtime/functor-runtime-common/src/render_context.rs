use std::sync::Arc;

use cgmath::{Matrix4, Vector3};

use crate::{asset::AssetCache, color_space::OutputAlpha, fog::Fog, FrameTime, Light};

/// Which rendering pass is in flight. `DepthOnly` (e.g. filling a shadow map)
/// draws geometry with a trivial depth material from the light's viewpoint;
/// `Forward` is the normal shaded pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RenderPass {
    #[default]
    Forward,
    DepthOnly,
}

/// Shadow data made available to the forward pass: the directional light's depth
/// map and the matrix that projects a world position into that light's clip
/// space (for sampling the map).
#[derive(Clone, Copy)]
pub struct ShadowUniforms {
    pub depth_texture: glow::Texture,
    pub light_space_matrix: Matrix4<f32>,
    /// Index (into the packed light array) of the light that cast this map, so
    /// the lit shader applies the shadow to that light's contribution only.
    pub light_index: i32,
}

/// Global override for how the scene is presented — a debug aid, not a
/// per-material choice. `Default` uses each node's own material. Normal and
/// tangent modes replace it with a diagnostic shader; transparent mode keeps
/// authored shading but changes the scene pass's blending/depth policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DebugRenderMode {
    #[default]
    Default,
    /// Visualize world-space surface normals as RGB (`normal * 0.5 + 0.5`).
    Normals,
    /// Visualize world-space surface tangents as RGB (`tangent * 0.5 + 0.5`) —
    /// the guard for the tangent vertex attribute (glTF import + analytic
    /// generation), as `Normals` is for normals.
    Tangents,
    /// Draw the nearest authored surface with constant-alpha blending, then
    /// clear scene depth. Diagnostic lines rendered afterward remain opaque
    /// and visible through the scene.
    Transparent,
    /// Normal shading plus a physics wireframe overlay: the live world's
    /// colliders/contacts as colored lines (rapier's debug renderer via
    /// `physics::World::debug_lines`), making declared-vs-simulated divergence
    /// visible at a glance. Both native and web shells draw the shared
    /// `render_debug_lines` pass.
    Physics,
}

impl DebugRenderMode {
    /// The canonical lowercase label, used everywhere the mode crosses a text
    /// boundary: the `--debug-render` CLI flag, the `?debug-render=` URL query
    /// on wasm, the debug server's `/render-mode` body, and `/state`.
    pub fn label(&self) -> &'static str {
        match self {
            DebugRenderMode::Default => "default",
            DebugRenderMode::Normals => "normals",
            DebugRenderMode::Tangents => "tangents",
            DebugRenderMode::Transparent => "transparent",
            DebugRenderMode::Physics => "physics",
        }
    }

    /// Parse a label back into a mode (case-insensitive). `None` for anything
    /// unrecognized, so callers can report it rather than silently defaulting.
    pub fn from_label(s: &str) -> Option<DebugRenderMode> {
        match s.trim().to_ascii_lowercase().as_str() {
            "default" => Some(DebugRenderMode::Default),
            "normals" => Some(DebugRenderMode::Normals),
            "tangents" => Some(DebugRenderMode::Tangents),
            "transparent" => Some(DebugRenderMode::Transparent),
            "physics" => Some(DebugRenderMode::Physics),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::DebugRenderMode;

    #[test]
    fn from_label_roundtrips_every_variant() {
        for mode in [
            DebugRenderMode::Default,
            DebugRenderMode::Normals,
            DebugRenderMode::Tangents,
            DebugRenderMode::Transparent,
            DebugRenderMode::Physics,
        ] {
            assert_eq!(DebugRenderMode::from_label(mode.label()), Some(mode));
        }
    }

    #[test]
    fn from_label_is_case_insensitive_and_trims() {
        assert_eq!(
            DebugRenderMode::from_label("  NORMALS "),
            Some(DebugRenderMode::Normals)
        );
    }

    #[test]
    fn from_label_rejects_unknown() {
        assert_eq!(DebugRenderMode::from_label("bogus"), None);
        assert_eq!(DebugRenderMode::from_label(""), None);
    }
}

/// What the current pass does when it walks into a
/// [`SceneObject::Opacity`](crate::scene3d::SceneObject::Opacity) subtree.
///
/// The ordinary 3D forward pass splits: it walks the scene once with
/// [`Defer`](OpacityStage::Defer) (opaque geometry only), then walks the
/// collected translucent nodes back-to-front with [`Draw`](OpacityStage::Draw).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpacityStage {
    /// Skip the subtree — it is drawn later by the transparent pass, or (in the
    /// shadow/depth pass) not at all, so translucent geometry casts no shadow.
    Defer,
    /// Draw the subtree now, with the pass's constant-alpha blending set from
    /// the accumulated opacity.
    Draw,
    /// Draw the subtree inline as a plain group, IGNORING its alpha. Used by
    /// passes that already own the blend state for their own reason: the
    /// transparent-debug mode (the whole scene is uniformly translucent there)
    /// and the 2D sprite pass (straight-alpha painter's order; an `Opacity`
    /// node cannot occur there anyway — `Scene.opacity` builds a `Scene.t`).
    Ignore,
}

pub struct RenderContext<'a> {
    pub gl: &'a glow::Context,
    pub shader_version: &'a str,
    /// Whether this pass's fragment shaders encode linear→sRGB in the
    /// `functorOutput` epilogue. Derived by the RENDERER ALONE from "is the
    /// current attachment sRGB?": always `false` for render-target /
    /// composite-input passes (their `SRGB8_ALPHA8` attachments encode in
    /// hardware), and the shell-declared
    /// [`SceneContext::set_output_colorspace`](crate::SceneContext::set_output_colorspace)
    /// for caller-framebuffer passes. Materials and effects must only FORWARD
    /// this value to the uniform — never decide it — so double encoding is
    /// impossible by construction (see `crate::color_space`).
    pub output_srgb_encode: bool,
    pub asset_cache: Arc<AssetCache>,
    pub frame_time: FrameTime,
    pub debug_render_mode: DebugRenderMode,
    /// Frame-level lights (from `Frame.lights`), read by `LitMaterial`.
    pub lights: &'a [Light],
    /// Which pass is rendering (forward vs. a depth-only shadow pass).
    pub render_pass: RenderPass,
    /// Whether the ENCLOSING pass already has GL blending configured — the 2D
    /// sprite pass (straight alpha over) and the transparent-debug pass
    /// (constant alpha) both do. The ordinary 3D forward pass does not, so a
    /// translucent material there has to switch blending on for its own
    /// subtree and switch it back off after. This flag is what stops that
    /// restore from clobbering a pass that wanted blending all along.
    pub pass_blends: bool,
    /// Whether an ANCESTOR node in this pass already turned blending on for the
    /// subtree currently being drawn. `Material` nodes nest, so without this a
    /// translucent inner material would `disable(BLEND)` on the way out and
    /// leave its outer material's remaining siblings drawing unblended. Only
    /// the node that actually transitioned blending off→on restores it.
    ///
    /// A `Cell` because scene rendering walks an immutably-borrowed context on
    /// one thread; nothing here is shared across threads.
    pub blend_active: std::cell::Cell<bool>,
    /// The pass's own alpha mode: [`OutputAlpha::Blend`] for the 2D sprite
    /// pass (straight-alpha over), [`OutputAlpha::Opaque`] everywhere else.
    /// Read through [`RenderContext::output_alpha`].
    pub pass_alpha: OutputAlpha,
    /// How this pass treats `Scene.opacity` subtrees.
    pub opacity_stage: OpacityStage,
    /// The opacity accumulated by enclosing `Opacity` nodes during an
    /// [`OpacityStage::Draw`] walk — the value currently programmed into
    /// `glBlendColor`. Nested opacities multiply into it and restore it on the
    /// way out. A `Cell` for the same reason as `blend_active`.
    pub opacity: std::cell::Cell<f32>,
    /// The directional shadow map + light matrix, when shadows are active.
    /// `None` during the depth pass and when no light casts shadows.
    pub shadow: Option<ShadowUniforms>,
    /// Frame-level distance fog (from `Frame.fog`), applied by every forward
    /// material. `None` during depth passes and fog-less frames. The
    /// normals/tangents debug materials ignore it (no fog block in their
    /// shaders); the physics overlay mode shades normally, so fog applies.
    pub fog: Option<&'a Fog>,
    /// The sky gradient drawn behind this pass, `(horizon, zenith)`
    /// ([`Frame::drawn_sky_gradient`](crate::Frame::drawn_sky_gradient)): fog
    /// then blends toward the sky color behind each fragment.
    pub sky_gradient: Option<([f32; 3], [f32; 3])>,
    /// The pass camera's world position — frame-constant, computed once per
    /// pass rather than per draw (the fog shader blends by distance from it).
    pub camera_pos: Vector3<f32>,
    /// Stable center-camera data used only for terrain LOD selection.
    ///
    /// Stereo shells render the same [`Frame`](crate::Frame) twice with
    /// per-eye view cameras. Keeping terrain selection tied to one live
    /// tracked center pose makes both eyes draw the exact same patch set,
    /// avoiding binocular shimmer while preserving per-eye rasterization.
    pub lod_camera_pos: Vector3<f32>,
    /// World-to-clip matrices whose frusta are unioned for culling. Stereo
    /// shells provide both tracked eyes; mono passes use only element zero.
    pub lod_view_projections: [Matrix4<f32>; 2],
    pub lod_frustum_count: usize,
    /// Vertical projection scale (`cot(fov_y / 2)`), used to turn terrain
    /// world-space vertex spacing into projected pixels.
    pub lod_projection_scale: f32,
    pub viewport_height: f32,
    /// The fog terrain LOD may coarsen under: `fog`, unless an unfogged
    /// skybox is drawn behind the terrain, whose silhouette then stays at
    /// full contrast however fogged the terrain is.
    pub lod_fog: Option<&'a Fog>,
    /// [`Frame::fog_cull_distance`](crate::Frame::fog_cull_distance): terrain
    /// skips patches wholly past it.
    pub fog_cull_distance: Option<f32>,
    /// Both eyes are drawn at once ([`crate::multiview`]): `shader_version`
    /// builds two-view programs.
    pub both_eyes: bool,
    /// Unique per constructed context ([`next_pass_serial`]). Lights, shadow,
    /// fog, camera and the view/projection every draw receives are constant
    /// for a context, so [`PassUniforms`] uploads them once per program.
    pub pass_serial: u64,
    /// This pass fills a shadow map, so `Scene.castShadows(false, …)`
    /// subtrees are skipped. Other depth-only passes leave it `false`.
    pub shadow_casters: bool,
    /// In a `shadow_casters` pass, inside a `Scene.castShadows(false, …)`
    /// subtree with no nearer `true`. A `Cell` like `opacity`.
    pub shadow_off: std::cell::Cell<bool>,
    /// The nearest enclosing `Scene.daylight` amount, 1 outside any. A `Cell`
    /// like `opacity`.
    pub daylight: std::cell::Cell<f32>,
    /// The blend pass in flight (`Scene.multiply` / `Scene.additive` /
    /// `Scene.reflection` materials), or `None` in every other pass, where
    /// blend materials draw nothing.
    pub blend_stage: Option<crate::BlendMode>,
    /// In a blend pass, inside the blend material being drawn: only then do
    /// leaves draw. A `Cell` like `opacity`.
    pub blend_inside: std::cell::Cell<bool>,
    /// The sky `Scene.reflection` reflects, `(horizon, zenith)` as authored:
    /// the frame's sky gradient, or its background colour twice.
    pub reflection_sky: ([f32; 3], [f32; 3]),
}

/// A fresh [`RenderContext::pass_serial`]; never 0 (a program's "no pass yet").
pub(crate) fn next_pass_serial() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// The pass whose constants a program last uploaded. Lives beside the program
/// (in its uniforms), so a recreated program starts with none.
#[derive(Default)]
pub(crate) struct PassUniforms(std::cell::Cell<u64>);

impl PassUniforms {
    /// True on the program's first draw in `ctx`'s pass: upload the pass
    /// constants now. Uniform values persist in the program between draws.
    pub fn begin(&self, ctx: &RenderContext) -> bool {
        let first = self.0.get() != ctx.pass_serial;
        self.0.set(ctx.pass_serial);
        first
    }
}

/// One `T` for drawing a single view and another for drawing both eyes at
/// once: a program only draws into a framebuffer with as many views as it.
pub(crate) struct PerView<T>([Option<T>; 2]);

impl<T> PerView<T> {
    pub const fn new() -> Self {
        Self([None, None])
    }

    pub fn get(&self, ctx: &RenderContext) -> Option<&T> {
        self.0[ctx.both_eyes as usize].as_ref()
    }

    pub fn set(&mut self, ctx: &RenderContext, value: T) {
        self.0[ctx.both_eyes as usize] = Some(value);
    }

    pub fn get_or_insert_with(&mut self, ctx: &RenderContext, make: impl FnOnce() -> T) -> &mut T {
        self.0[ctx.both_eyes as usize].get_or_insert_with(make)
    }
}

impl RenderContext<'_> {
    /// The alpha mode a draw forwards to the `functorOutput` epilogue: BLEND
    /// exactly where GL blends by source alpha — the sprite pass and a
    /// translucent material's subtree (`blend_active`) — OPAQUE elsewhere.
    pub fn output_alpha(&self) -> OutputAlpha {
        if self.blend_active.get() {
            OutputAlpha::Blend
        } else {
            self.pass_alpha
        }
    }
}
