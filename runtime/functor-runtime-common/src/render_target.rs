use glow::HasContext;
use serde::{Deserialize, Serialize};

use crate::frame::Frame;
use crate::scene3d::{Scene3D, SceneObject};

pub const DEFAULT_RENDER_TARGET_SIZE: u32 = 512;

/// Added to the mip level a screen samples: half a level sharper, which keeps
/// text crisp and most of the mips' steadiness.
pub(crate) const MIP_BIAS: f32 = -0.5;

/// Frames a changed retained pass may be put off before it renders anyway.
pub const RETAINED_MAX_WAIT: u64 = 2;

/// A named offscreen render target, declared once by the game and used at both
/// sites: the writer (`Frame::with_render_target`, which renders an inner frame
/// into it each frame) and the reader (`TextureDescription::RenderTarget`,
/// sampling it from a material). The name is the cross-frame identity — the
/// runtime keys its GPU buffers by it, so it survives hot reloads and frame
/// rebuilds. SRGB8_ALPHA8 only for now — color-renderable on every target we
/// ship (GL 4.1 / WebGL2 / GLES3), and the sRGB storage is what keeps target
/// passes gamma-correct with hardware encode/decode (see `crate::color_space`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RenderTargetDescriptor {
    pub id: String,
    pub width: u32,
    pub height: u32,
}

impl RenderTargetDescriptor {
    pub fn new(id: impl Into<String>) -> RenderTargetDescriptor {
        RenderTargetDescriptor {
            id: id.into(),
            width: DEFAULT_RENDER_TARGET_SIZE,
            height: DEFAULT_RENDER_TARGET_SIZE,
        }
    }

    /// Subject-first so it pipes (`rt |> RenderTarget.sized(w, h)`); sizes are
    /// f32 at the boundary (Functor Lang numbers are floats), clamped to at least 1.
    pub fn sized(self, width: f32, height: f32) -> RenderTargetDescriptor {
        RenderTargetDescriptor {
            width: width.max(1.0) as u32,
            height: height.max(1.0) as u32,
            ..self
        }
    }
}

/// The GPU side of a render target: a double-buffered FBO pair (own
/// SRGB8_ALPHA8 color texture each, one shared depth renderbuffer). Readers
/// sample the *read* texture while the pass writes the other one, then the
/// pair swaps — so a scene that samples its own target (a monitor visible to
/// its own camera) sees last frame's image instead of a GL feedback loop. The
/// textures are sRGB (this is color — writes hardware-encode, reads
/// hardware-decode; see `crate::color_space`) and mipmapped: a pane of text
/// seen small or at a slant shimmers without.
pub struct RenderTargetBuffers {
    fbos: [glow::Framebuffer; 2],
    textures: [glow::Texture; 2],
    depth_rbo: glow::Renderbuffer,
    read_index: usize,
    pub width: u32,
    pub height: u32,
    /// What the read texture shows, when a pass drawing the same again may be
    /// skipped (see [`RetainedPass`]). Held here so new buffers start empty.
    pub retained: Option<RetainedPass>,
    /// The frame id a changed retained pass was first put off at, to spread
    /// re-renders over frames (see `SceneContext::target_pass_due`).
    pub deferred_since: Option<u64>,
}

/// A target pass whose image can be reused: its scene is one `Scene.memo`
/// value (compared by identity, so free), and nothing it draws changes unless
/// the frame does. A frame naming the same scene value, with the same
/// camera, lights and the rest, while the asset cache's progress stands
/// still, would draw the same pixels: the pass is skipped and the target keeps
/// its image. Typically a UI pane that changes a few times a second.
#[derive(Clone)]
pub struct RetainedPass {
    /// The frame drawn; its scene is a `Shared` value (a cheap clone).
    frame: Frame,
    stamp: PassStamp,
}

/// What a pass reads besides its frame: the asset cache's
/// [`settled_revision`](crate::asset::AssetCache::settled_revision) (an asset
/// loading or reloading changes what a scene draws) and the debug render mode.
pub type PassStamp = (u64, crate::DebugRenderMode);

/// Whether `obj` may be a [`RetainedPass`]'s scene: one shared value. Not a
/// `Scene.group`'s, a `Shared` right around a `Group`: one rebuilt every frame
/// (an animated feed) must also render every frame. `Scene.memo` returns one
/// that may.
pub(crate) fn retainable(obj: &SceneObject) -> bool {
    matches!(obj, SceneObject::Shared(inner) if !matches!(**inner, SceneObject::Group(_)))
}

impl RetainedPass {
    /// The pass `frame` draws, when it may be reused; `None` when it can't —
    /// an asset is still loading (`stamp` is `None`), its scene isn't one
    /// shared value, or it draws something that changes on its own: a model
    /// (its clip plays on the game clock), terrain, another target's texture,
    /// 2D sprite layers, or the passthrough stand-in room.
    pub fn of(frame: &Frame, stamp: Option<PassStamp>) -> Option<RetainedPass> {
        let stamp = stamp?;
        let SceneObject::Shared(scene) = &frame.scene.obj else {
            return None;
        };
        if !retainable(&frame.scene.obj)
            || !frame.sprite_layers.is_empty()
            || frame.passthrough
            || frame.stand_in_room.is_some()
            || !draws_only_itself(scene)
        {
            return None;
        }
        Some(RetainedPass {
            frame: frame.clone(),
            stamp,
        })
    }

    /// Whether `frame` would draw what this pass drew.
    pub fn matches(&self, frame: &Frame, stamp: Option<PassStamp>) -> bool {
        stamp == Some(self.stamp) && same_pass(&self.frame, frame)
    }
}

/// `a == b`, but the scene objects by identity — no deep walk, no clone.
/// Destructured so a new `Frame` field fails to compile until compared here.
fn same_pass(a: &Frame, b: &Frame) -> bool {
    let Frame {
        camera,
        scene,
        lights,
        render_targets,
        ui_targets,
        web_pages,
        portals,
        portals_from,
        fog,
        skybox,
        clear_color,
        sky_zenith,
        sprite_layers,
        pure_2d,
        passthrough,
        stand_in_room,
        surface_grid,
        fused_room,
        room_occlusion,
        // Only the main view draws it.
        close_up: _,
    } = a;
    let same_scene = match (&scene.obj, &b.scene.obj) {
        (SceneObject::Shared(x), SceneObject::Shared(y)) => std::sync::Arc::ptr_eq(x, y),
        _ => false,
    };
    same_scene
        && scene.xform == b.scene.xform
        && *camera == b.camera
        && *lights == b.lights
        && *render_targets == b.render_targets
        && *ui_targets == b.ui_targets
        && *web_pages == b.web_pages
        && *portals == b.portals
        && *portals_from == b.portals_from
        && *fog == b.fog
        && *skybox == b.skybox
        && *clear_color == b.clear_color
        && *sky_zenith == b.sky_zenith
        && *sprite_layers == b.sprite_layers
        && *pure_2d == b.pure_2d
        && *passthrough == b.passthrough
        && *stand_in_room == b.stand_in_room
        && *surface_grid == b.surface_grid
        && *fused_room == b.fused_room
        && *room_occlusion == b.room_occlusion
}

/// Whether a scene's pixels depend only on the scene: no models, terrain or
/// render-target textures.
fn draws_only_itself(obj: &SceneObject) -> bool {
    use SceneObject::*;
    let all = |children: &[Scene3D]| children.iter().all(|c| draws_only_itself(&c.obj));
    match obj.resolved() {
        Geometry(_) => true,
        Model(_) | Terrain(_) => false,
        Material(material, children) => !material.samples_render_target() && all(children),
        Group(children)
        | Opacity(_, children)
        | Cells(_, children)
        | CastShadows(_, children)
        | Daylight(_, children)
        | Resident(children)
        | Facing(children) => all(children),
        Instanced { template, .. } => draws_only_itself(&template.obj),
        Shared(_) => unreachable!("resolved"),
    }
}

impl RenderTargetBuffers {
    pub fn new(
        gl: &glow::Context,
        width: u32,
        height: u32,
        clear: [f32; 3],
    ) -> RenderTargetBuffers {
        let width = width.max(1);
        let height = height.max(1);
        unsafe {
            let depth_rbo = gl.create_renderbuffer().expect("render target depth rbo");
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth_rbo));
            gl.renderbuffer_storage(
                glow::RENDERBUFFER,
                glow::DEPTH_COMPONENT24,
                width as i32,
                height as i32,
            );

            let mut fbos = [None; 2];
            let mut textures = [None; 2];
            for i in 0..2 {
                let texture = gl.create_texture().expect("render target texture");
                crate::gpu_counters::gpu_counters().texture_created();
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::SRGB8_ALPHA8 as i32,
                    width as i32,
                    height as i32,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(None),
                );
                gl.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_MIN_FILTER,
                    glow::LINEAR_MIPMAP_LINEAR as i32,
                );
                gl.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_MAG_FILTER,
                    glow::LINEAR as i32,
                );
                gl.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_WRAP_S,
                    glow::CLAMP_TO_EDGE as i32,
                );
                gl.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_WRAP_T,
                    glow::CLAMP_TO_EDGE as i32,
                );

                let fbo = gl.create_framebuffer().expect("render target fbo");
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
                gl.framebuffer_texture_2d(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(texture),
                    0,
                );
                gl.framebuffer_renderbuffer(
                    glow::FRAMEBUFFER,
                    glow::DEPTH_ATTACHMENT,
                    glow::RENDERBUFFER,
                    Some(depth_rbo),
                );

                // Clear to the pass's background (the fog color when the
                // target frame declares fog) so a read before the first write
                // (frame 1 of a self-viewing target) shows the clear color,
                // never uninitialized memory. sRGB attachment: decode the
                // authored clear; the hardware encodes it back on write.
                gl.disable(glow::SCISSOR_TEST);
                gl.viewport(0, 0, width as i32, height as i32);
                let clear = crate::color_space::srgb_to_linear3(clear);
                gl.clear_color(clear[0], clear[1], clear[2], 1.0);
                crate::color_space::set_srgb_write(gl, true);
                gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
                crate::color_space::set_srgb_write(gl, false);
                crate::texture::build_mips(gl, crate::texture::DEFAULT_ANISOTROPY);

                fbos[i] = Some(fbo);
                textures[i] = Some(texture);
            }

            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.bind_renderbuffer(glow::RENDERBUFFER, None);
            gl.bind_texture(glow::TEXTURE_2D, None);

            RenderTargetBuffers {
                fbos: [fbos[0].unwrap(), fbos[1].unwrap()],
                textures: [textures[0].unwrap(), textures[1].unwrap()],
                depth_rbo,
                read_index: 0,
                width,
                height,
                retained: None,
                deferred_since: None,
            }
        }
    }

    /// The texture materials sample this frame (last completed write).
    pub fn read_texture(&self) -> glow::Texture {
        self.textures[self.read_index]
    }

    /// The framebuffer the current target pass renders into.
    pub fn write_fbo(&self) -> glow::Framebuffer {
        self.fbos[1 - self.read_index]
    }

    /// Publish the just-written buffer, its mips made from it: subsequent
    /// reads sample it.
    pub fn publish(&mut self, gl: &glow::Context) {
        self.read_index = 1 - self.read_index;
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(self.read_texture()));
            gl.generate_mipmap(glow::TEXTURE_2D);
            gl.bind_texture(glow::TEXTURE_2D, None);
        }
    }

    /// Free the GL objects (used when a target is recreated at a new size).
    pub fn delete(&self, gl: &glow::Context) {
        unsafe {
            for fbo in self.fbos {
                gl.delete_framebuffer(fbo);
            }
            for texture in self.textures {
                gl.delete_texture(texture);
                crate::gpu_counters::gpu_counters().texture_deleted();
            }
            gl.delete_renderbuffer(self.depth_rbo);
        }
    }
}

/// A warning line visible on every target (`eprintln!` has no console on wasm).
#[cfg(target_arch = "wasm32")]
pub(crate) fn warn_line(message: &str) {
    web_sys::console::warn_1(&wasm_bindgen::JsValue::from_str(message));
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn warn_line(message: &str) {
    eprintln!("{}", message);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_defaults_to_512() {
        let rt = RenderTargetDescriptor::new("feed");
        assert_eq!(rt.id, "feed");
        assert_eq!((rt.width, rt.height), (512, 512));
    }

    const M: crate::DebugRenderMode = crate::DebugRenderMode::Default;

    fn shared(scene: Scene3D) -> Scene3D {
        Scene3D {
            obj: SceneObject::Shared(std::sync::Arc::new(scene.obj)),
            xform: scene.xform,
        }
    }

    fn pane(scene: Scene3D) -> Frame {
        Frame::new(crate::Camera::default(), scene)
    }

    #[test]
    fn an_unchanged_memoized_pass_is_reused() {
        let frame = pane(shared(Scene3D::cube()));
        let retained = RetainedPass::of(&frame, Some((1, M))).expect("a shared scene is retained");
        assert!(retained.matches(&frame.clone(), Some((1, M))));
    }

    #[test]
    fn a_new_scene_value_camera_or_asset_renders_again() {
        let frame = pane(shared(Scene3D::cube()));
        let retained = RetainedPass::of(&frame, Some((1, M))).unwrap();
        // Equal but rebuilt: a different value, so it renders (identity is the
        // free comparison; an equal rebuild is rare and only costs a render).
        assert!(!retained.matches(&pane(shared(Scene3D::cube())), Some((1, M))));
        let mut moved = frame.clone();
        moved.camera.eye = [0.0, 0.0, 5.0];
        assert!(!retained.matches(&moved, Some((1, M))));
        let mut placed = frame.clone();
        placed.scene.xform = cgmath::Matrix4::from_scale(2.0);
        assert!(!retained.matches(&placed, Some((1, M))));
        assert!(!retained.matches(&frame, Some((2, M))));
        assert!(!retained.matches(&frame, None));
        assert!(RetainedPass::of(&frame, None).is_none());
    }

    #[test]
    fn only_a_self_contained_shared_scene_is_retained() {
        assert!(RetainedPass::of(&pane(Scene3D::cube()), Some((0, M))).is_none());
        let screen = Scene3D {
            obj: SceneObject::Material(
                crate::scene3d::MaterialDescription::Texture(
                    crate::scene3d::TextureDescription::RenderTarget("other".into()),
                ),
                vec![Scene3D::quad()],
            ),
            xform: cgmath::Matrix4::from_scale(1.0),
        };
        assert!(RetainedPass::of(&pane(shared(screen)), Some((0, M))).is_none());
    }

    #[test]
    fn sized_truncates_and_clamps_to_one() {
        let rt = RenderTargetDescriptor::new("feed").sized(256.9, 128.0);
        assert_eq!((rt.width, rt.height), (256, 128));
        let rt = RenderTargetDescriptor::new("feed").sized(-4.0, 0.0);
        assert_eq!((rt.width, rt.height), (1, 1));
    }
}
