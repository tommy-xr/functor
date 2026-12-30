use cgmath::{Matrix4, SquareMatrix};
use serde::{Deserialize, Serialize};

use crate::{
    fog::Fog, render_target::RenderTargetDescriptor, skybox::SkyboxDescription, ui::View, Camera,
    Light, Scene3D, SceneObject, SpriteLayer,
};

fn is_false(value: &bool) -> bool {
    !*value
}

/// A named offscreen pass: `frame` (its own camera/scene/lights) is rendered
/// into `target`'s texture before the owning frame's main pass, and sampled via
/// `TextureDescription::RenderTarget(target.id)`.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct RenderTargetPass {
    pub target: RenderTargetDescriptor,
    pub frame: Frame,
}

/// A named UI pass: `view` (a `Ui.*` tree) is painted into `target`'s texture
/// before the owning frame's main pass, and sampled via `Scene.screen` like
/// any render target. Display-only for now: interactive widgets render in
/// their resting state and their handlers are inert.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct UiTargetPass {
    pub target: RenderTargetDescriptor,
    pub view: View,
}

/// A live web page shown on `target` (`Frame.withWebPage`), on a shell with a
/// browser (Quest). `pointer` is what points at the page, 0..1 from its top
/// left; `pressed`, whether it is down; `scroll`, page pixels a second (+ down).
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct WebPagePass {
    pub target: RenderTargetDescriptor,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pointer: Option<[f32; 2]>,
    #[serde(default)]
    pub pressed: bool,
    #[serde(default)]
    pub scroll: f32,
    /// The page's size on the target: 1 its own, 2 twice as big.
    #[serde(default = "one")]
    pub zoom: f32,
    #[serde(default)]
    pub back: bool,
    #[serde(default)]
    pub forward: bool,
    #[serde(default)]
    pub reload: bool,
}

fn one() -> f32 {
    1.0
}

/// What a game's `draw` returns each frame: a 3D pass plus any ordered 2D
/// sprite layers. Intentionally a growable record (post-processing etc. can be
/// added later) so the render boundary signature doesn't churn.
///
/// `PartialEq` is the structural walk behind `Frame.equals`: every field —
/// camera, scene, lights (ordered), render-target passes (ordered), ui-target
/// passes (ordered), fog,
/// skybox, clear color, 2D layers (ordered), and the `pure_2d` marker. It
/// inherits [`Scene3D`]'s rules: floats compare exactly, assets compare by
/// locator, and animation compares as declared.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Frame {
    pub camera: Camera,
    pub scene: Scene3D,
    #[serde(default)]
    pub lights: Vec<Light>,
    /// Offscreen passes rendered (in order) before the main pass. Nested
    /// targets inside a target's own frame are ignored (depth 1 for now).
    #[serde(default)]
    pub render_targets: Vec<RenderTargetPass>,
    /// UI views painted into render targets (in order) before the main pass
    /// (`Frame.withUiTarget`). Skipped when empty so older wire frames — and
    /// frames that never use the feature — serialize unchanged.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ui_targets: Vec<UiTargetPass>,
    /// Web pages shown on render targets (`Frame.withWebPage`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub web_pages: Vec<WebPagePass>,
    /// Frames seen through openings in this one (`Frame.withPortal`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub portals: Vec<crate::portal::PortalPass>,
    /// Where the player stood when the game chose this frame's space
    /// (`Frame.withPortalsFrom`); the camera's eye when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub portals_from: Option<[f32; 3]>,
    /// Frame-level distance fog; its color also drives the pass's clear color.
    #[serde(default)]
    pub fog: Option<Fog>,
    /// A cubemap skybox drawn behind everything (fog does not apply to it).
    #[serde(default)]
    pub skybox: Option<SkyboxDescription>,
    /// Explicit background clear color (`Frame.withClearColor`). When set it
    /// wins over the fog-color-as-clear-color default; when `None` the clear
    /// color falls back to the fog color, else the engine default. It only
    /// paints the background — it does not affect fog blending.
    #[serde(default)]
    pub clear_color: Option<[f32; 3]>,
    /// A sky gradient's zenith color (`Frame.withSkyGradient`): the
    /// background fades from the clear color at the horizon to it straight
    /// up, and fog blends toward that sky rather than one flat color.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sky_zenith: Option<[f32; 3]>,
    /// Ordered center-origin, Y-up 2D passes. They render after the 3D scene;
    /// later layers appear above earlier ones.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sprite_layers: Vec<SpriteLayer>,
    /// Explicitly marks `Frame.create2D` output. Structural inspection cannot
    /// distinguish a 2D frame from an empty 3D world with a HUD/skybox.
    #[serde(default, skip_serializing_if = "is_false")]
    pub pure_2d: bool,
    /// The background is the real world (`Frame.withPassthrough`): no skybox,
    /// and a headset compositing its camera feed under the eye buffer clears
    /// it to transparent. Elsewhere the renderer draws the stand-in room
    /// (`crate::passthrough_room`) over a [`PASSTHROUGH_PLACEHOLDER`] clear.
    #[serde(default, skip_serializing_if = "is_false")]
    pub passthrough: bool,
    /// Geometry standing in for the real room (`Frame.withStandInRoom`):
    /// drawn with a passthrough frame's scene wherever the stand-in room is,
    /// and rendered as the environment depth there under `Xr.scene`.
    /// Boxed so frames without one stay their old size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stand_in_room: Option<Box<Scene3D>>,
    /// A grid shaded onto the room's surfaces (`Frame.withSurfaceGrid`),
    /// wherever the frame has environment depth.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_grid: Option<crate::surface_grid::SurfaceGrid>,
    /// The room fused from the environment depth (`Frame.withFusedRoom`),
    /// drawn with this grid's lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fused_room: Option<crate::surface_grid::SurfaceGrid>,
    /// Real surfaces hide the scene behind them (`Frame.withRoomOcclusion`),
    /// wherever the frame has environment depth.
    #[serde(default, skip_serializing_if = "is_false")]
    pub room_occlusion: bool,
    /// A scene drawn again nearer than the camera's near plane
    /// (`Frame.withCloseUp`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_up: Option<Box<crate::close_up::CloseUp>>,
}

/// The clear under a passthrough frame's stand-in room wherever no real feed
/// is composited (desktop, web, or a headset with passthrough off).
pub const PASSTHROUGH_PLACEHOLDER: [f32; 3] = [0.5, 0.5, 0.5];

impl Frame {
    /// Unlit frame (no lights): lit surfaces get only their ambient term until
    /// lights are supplied on the `lights` field.
    pub fn new(camera: Camera, scene: Scene3D) -> Frame {
        Frame {
            camera,
            scene,
            lights: vec![],
            render_targets: vec![],
            ui_targets: vec![],
            web_pages: vec![],
            portals: vec![],
            portals_from: None,
            fog: None,
            skybox: None,
            clear_color: None,
            sky_zenith: None,
            sprite_layers: vec![],
            pure_2d: false,
            passthrough: false,
            stand_in_room: None,
            surface_grid: None,
            fused_room: None,
            room_occlusion: false,
            close_up: None,
        }
    }

    /// A pure sprite frame produced by `Frame.create2D`.
    pub fn new_2d(layer: SpriteLayer) -> Frame {
        let empty = Scene3D {
            obj: SceneObject::Group(vec![]),
            xform: Matrix4::identity(),
        };
        let mut frame = Frame::new(Camera::default(), empty);
        frame.pure_2d = true;
        frame.sprite_layers.push(layer);
        frame
    }

    /// The background clear color for this frame's pass: the passthrough
    /// placeholder for a `Frame.withPassthrough` frame, else the explicit
    /// `Frame.withClearColor` override when set, otherwise the fog color, else
    /// the engine default (`fog::clear_color`).
    pub fn resolved_clear_color(&self) -> [f32; 3] {
        if self.passthrough {
            return PASSTHROUGH_PLACEHOLDER;
        }
        self.clear_color
            .unwrap_or_else(|| crate::fog::clear_color(self.fog.as_ref()))
    }

    /// The distance past which nothing this frame draws can be told from its
    /// background: the fog's [`end`](crate::fog::Fog::end), when the pass
    /// clears to the fog color with no skybox or passthrough behind it, or
    /// draws a sky gradient (fully fogged geometry takes the sky's color).
    /// Renderers may skip geometry entirely beyond it.
    pub fn fog_cull_distance(&self) -> Option<f32> {
        let fog = self.fog.as_ref()?;
        let background_is_fog = !self.passthrough
            && self.skybox.is_none()
            && (self.sky_zenith.is_some() || self.resolved_clear_color() == fog.color());
        background_is_fog.then(|| fog.end()).flatten()
    }

    /// The skybox to draw: none behind a passthrough frame, whose background
    /// is the real world.
    pub fn drawn_skybox(&self) -> Option<&SkyboxDescription> {
        self.skybox.as_ref().filter(|_| !self.passthrough)
    }

    /// The sky gradient to draw, as `(horizon, zenith)`: the horizon is the
    /// resolved clear color. None behind a passthrough frame or a cubemap
    /// skybox, which replace the background it paints.
    pub fn drawn_sky_gradient(&self) -> Option<([f32; 3], [f32; 3])> {
        self.sky_zenith
            .filter(|_| !self.passthrough && self.skybox.is_none())
            .map(|zenith| (self.resolved_clear_color(), zenith))
    }

    /// The sky `Scene.reflection` reflects, `(horizon, zenith)`: the drawn
    /// sky gradient, else the background colour at both ends.
    pub fn reflection_sky(&self) -> ([f32; 3], [f32; 3]) {
        self.drawn_sky_gradient().unwrap_or_else(|| {
            let background = self.resolved_clear_color();
            (background, background)
        })
    }

    /// Whether the main view is the pure sprite frame produced by
    /// `Frame.create2D`. Mixed frames retain their real 3D pass and therefore
    /// use the runtime's 3D debug camera.
    pub fn is_pure_2d(&self) -> bool {
        self.pure_2d
    }

    /// Render `target_frame` into `target` each frame, before this frame's main
    /// pass. Subject-first so it pipes (`frame |> Frame.withRenderTarget(…)`);
    /// declaration order is render order.
    pub fn with_render_target(
        mut frame: Frame,
        target: RenderTargetDescriptor,
        target_frame: Frame,
    ) -> Frame {
        frame.render_targets.push(RenderTargetPass {
            target,
            frame: target_frame,
        });
        frame
    }

    /// Paint `view` (a `Ui.*` tree) into `target` each frame, before this
    /// frame's main pass, at the target's declared size. Subject-first so it
    /// pipes (`frame |> Frame.withUiTarget(…)`); declaration order is paint
    /// order, and — matching `withRenderTarget` — the FIRST declaration of an
    /// id wins (duplicates warn once and are skipped).
    pub fn with_ui_target(mut frame: Frame, target: RenderTargetDescriptor, view: View) -> Frame {
        frame.ui_targets.push(UiTargetPass { target, view });
        frame
    }

    /// Show the web page at `url` on `target`. Subject-first so it pipes.
    pub fn with_web_page(mut frame: Frame, pass: WebPagePass) -> Frame {
        frame.web_pages.push(pass);
        frame
    }

    /// See `through` through `opening`. Subject-first so it pipes.
    pub fn with_portal(mut frame: Frame, opening: crate::portal::Opening, through: Frame) -> Frame {
        frame.portals.push(crate::portal::PortalPass {
            opening,
            there: None,
            frame: through,
        });
        frame
    }

    /// See `through` through `opening`, which is `there` in its coordinates; an
    /// error unless they have the same shape. Subject-first so it pipes.
    pub fn with_portal_to(
        mut frame: Frame,
        opening: crate::portal::Opening,
        there: crate::portal::Opening,
        through: Frame,
    ) -> Result<Frame, String> {
        opening.from_there(&there)?;
        frame.portals.push(crate::portal::PortalPass { opening, there: Some(there), frame: through });
        Ok(frame)
    }

    /// Portals are entered on the way from `point`. Subject-first so it pipes.
    pub fn with_portals_from(mut frame: Frame, point: [f32; 3]) -> Frame {
        frame.portals_from = Some(point);
        frame
    }

    /// Distance fog for this frame's forward pass (all forward materials,
    /// including emissive; the fog color becomes the clear color). Subject-
    /// first so it pipes (`frame |> Frame.withFog(fog)`).
    pub fn with_fog(mut frame: Frame, fog: Fog) -> Frame {
        frame.fog = Some(fog);
        frame
    }

    /// A cubemap skybox for this frame's pass, drawn behind everything right
    /// after the clear. Subject-first so it pipes
    /// (`frame |> Frame.withSkybox(sky)`).
    pub fn with_skybox(mut frame: Frame, skybox: SkyboxDescription) -> Frame {
        frame.skybox = Some(skybox);
        frame
    }

    /// A vertical sky gradient behind the frame: the clear color at the
    /// horizon (the fog color by default) up to `zenith` overhead. Fog takes
    /// the sky's color behind each fragment, horizon included, so fully
    /// fogged geometry vanishes into it. Subject-first so it pipes.
    pub fn with_sky_gradient(mut frame: Frame, zenith: [f32; 3]) -> Frame {
        frame.sky_zenith = Some(zenith);
        frame
    }

    /// Draws `scene` once more for the slice from `near` to the camera's near
    /// plane, over the rest. Subject-first so it pipes.
    pub fn with_close_up(mut frame: Frame, near: f32, scene: Scene3D) -> Frame {
        frame.close_up = Some(Box::new(crate::close_up::CloseUp { near, scene }));
        frame
    }

    /// Explicit background clear color, overriding the fog-color default.
    /// Subject-last so it pipes (`frame |> Frame.withClearColor(r, g, b)`).
    pub fn with_clear_color(mut frame: Frame, r: f32, g: f32, b: f32) -> Frame {
        frame.clear_color = Some([r, g, b]);
        frame
    }

    /// Show the real world behind this frame (`Frame.withPassthrough`).
    pub fn with_passthrough(mut frame: Frame) -> Frame {
        frame.passthrough = true;
        frame
    }

    /// The stand-in room's geometry (`Frame.withStandInRoom`).
    pub fn with_stand_in_room(mut frame: Frame, room: Scene3D) -> Frame {
        frame.stand_in_room = Some(Box::new(room));
        frame
    }

    /// Shade `grid` onto the room's surfaces (`Frame.withSurfaceGrid`).
    pub fn with_surface_grid(mut frame: Frame, grid: crate::surface_grid::SurfaceGrid) -> Frame {
        frame.surface_grid = Some(grid);
        frame
    }

    /// Draw the fused room with `grid`'s lines (`Frame.withFusedRoom`).
    pub fn with_fused_room(mut frame: Frame, grid: crate::surface_grid::SurfaceGrid) -> Frame {
        frame.fused_room = Some(grid);
        frame
    }

    /// Hide the scene behind real surfaces (`Frame.withRoomOcclusion`).
    pub fn with_room_occlusion(mut frame: Frame) -> Frame {
        frame.room_occlusion = true;
        frame
    }

    /// The stand-in room geometry to draw: a passthrough frame's, wherever no
    /// camera feed is composited.
    pub fn drawn_stand_in_room(&self, feed_composited: bool) -> Option<&Scene3D> {
        self.stand_in_room
            .as_deref()
            .filter(|_| self.passthrough && !feed_composited)
    }

    /// Add a 2D layer above the 3D pass and any earlier sprite layers.
    pub fn with_2d(mut frame: Frame, layer: SpriteLayer) -> Frame {
        frame.sprite_layers.push(layer);
        frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fog::Fog, Scene3D};

    fn bare() -> Frame {
        Frame::new(Camera::default(), Scene3D::cube())
    }

    #[test]
    fn resolved_clear_color_defaults_to_engine_default() {
        assert_eq!(bare().resolved_clear_color(), [0.1, 0.2, 0.3]);
    }

    #[test]
    fn pure_2d_is_distinct_from_3d_and_mixed_frames() {
        let layer = SpriteLayer {
            camera: crate::Camera2D::new(16.0, 9.0),
            scene: Scene3D::quad(),
        };
        assert!(Frame::new_2d(layer.clone()).is_pure_2d());
        assert!(!Frame::new(Camera::default(), Scene3D::cube()).is_pure_2d());
        let empty_3d = Scene3D {
            obj: SceneObject::Group(vec![]),
            xform: Matrix4::identity(),
        };
        assert!(!Frame::with_2d(Frame::new(Camera::default(), empty_3d), layer).is_pure_2d());
    }

    #[test]
    fn resolved_clear_color_falls_back_to_fog_color() {
        let frame = Frame::with_fog(bare(), Fog::linear(4.0, 30.0, 0.5, 0.6, 0.7));
        assert_eq!(frame.resolved_clear_color(), [0.5, 0.6, 0.7]);
    }

    #[test]
    fn explicit_clear_color_wins_over_fog() {
        let frame = Frame::with_fog(bare(), Fog::linear(4.0, 30.0, 0.5, 0.6, 0.7));
        let frame = Frame::with_clear_color(frame, 0.0, 0.0, 0.0);
        assert_eq!(frame.resolved_clear_color(), [0.0, 0.0, 0.0]);
        // The fog itself is untouched — only the background clear changed.
        assert!(frame.fog.is_some());
    }

    #[test]
    fn passthrough_clears_to_the_placeholder_and_hides_the_skybox() {
        let sky = SkyboxDescription::new("px", "nx", "py", "ny", "pz", "nz");
        let frame = Frame::with_clear_color(Frame::with_skybox(bare(), sky), 1.0, 0.0, 0.0);
        assert!(frame.drawn_skybox().is_some());
        let frame = Frame::with_passthrough(frame);
        assert_eq!(frame.resolved_clear_color(), PASSTHROUGH_PLACEHOLDER);
        assert!(frame.drawn_skybox().is_none());
        // Additive on the wire: an opaque frame serializes without the field.
        assert!(!serde_json::to_string(&bare()).unwrap().contains("passthrough"));
    }

    #[test]
    fn fog_culls_only_when_the_background_is_the_fog() {
        let fogged = Frame::with_fog(bare(), Fog::linear(4.0, 30.0, 0.5, 0.6, 0.7));
        assert_eq!(fogged.fog_cull_distance(), Some(30.0));
        assert_eq!(bare().fog_cull_distance(), None);
        // A different background would show where fogged geometry was.
        let other = Frame::with_clear_color(fogged.clone(), 0.0, 0.0, 0.0);
        assert_eq!(other.fog_cull_distance(), None);
        let same = Frame::with_clear_color(fogged.clone(), 0.5, 0.6, 0.7);
        assert_eq!(same.fog_cull_distance(), Some(30.0));
        let sky = SkyboxDescription::new("px", "nx", "py", "ny", "pz", "nz");
        assert_eq!(Frame::with_skybox(fogged.clone(), sky).fog_cull_distance(), None);
        assert_eq!(Frame::with_passthrough(fogged).fog_cull_distance(), None);
    }

    #[test]
    fn a_sky_gradient_keeps_the_fog_cull_and_yields_to_a_skybox() {
        let fog = Fog::height(0.02, 0.05, 0.0, 4.0, 30.0, 0.5, 0.6, 0.7);
        let sky = Frame::with_sky_gradient(Frame::with_fog(bare(), fog), [0.1, 0.2, 0.9]);
        let gradient = Some(([0.5, 0.6, 0.7], [0.1, 0.2, 0.9]));
        assert_eq!(sky.drawn_sky_gradient(), gradient);
        assert_eq!(sky.fog_cull_distance(), Some(30.0));
        // The fog takes the sky's horizon, so a different clear still culls.
        let red = Frame::with_clear_color(sky.clone(), 1.0, 0.0, 0.0);
        assert_eq!(red.drawn_sky_gradient(), Some(([1.0, 0.0, 0.0], [0.1, 0.2, 0.9])));
        assert_eq!(red.fog_cull_distance(), Some(30.0));
        let cube = SkyboxDescription::new("px", "nx", "py", "ny", "pz", "nz");
        assert_eq!(Frame::with_skybox(sky.clone(), cube).drawn_sky_gradient(), None);
        assert_eq!(Frame::with_passthrough(sky).drawn_sky_gradient(), None);
        // Additive on the wire: a frame without one serializes without it.
        assert!(!serde_json::to_string(&bare()).unwrap().contains("sky_zenith"));
        assert!(!serde_json::to_string(&bare()).unwrap().contains("close_up"));
    }
}
