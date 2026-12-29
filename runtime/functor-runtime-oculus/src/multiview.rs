//! Both eyes in one two-layer swapchain, drawn by one set of draw calls
//! (`functor_runtime_common::multiview`). Off by default:
//! `adb shell setprop debug.functor.multiview 1`, then restart.

use crate::{create_swapchain, EglContext, Msrtt};
use glow::HasContext;
use openxr as xr;

const EXTENSION: &str = "GL_OVR_multiview2";
const MSAA_EXTENSION: &str = "GL_OVR_multiview_multisampled_render_to_texture";

/// The extensions' entry points, which glow does not expose. Arguments:
/// target, attachment, texture, level, (samples,) first layer, layers.
#[derive(Clone, Copy)]
struct Attach {
    plain: unsafe extern "system" fn(u32, u32, u32, i32, i32, i32),
    /// `None` when the driver lacks [`MSAA_EXTENSION`].
    multisample: Option<unsafe extern "system" fn(u32, u32, u32, i32, i32, i32, i32)>,
}

impl Attach {
    /// `None` when the driver cannot draw both eyes at once.
    fn load(gl: &glow::Context, egl: &EglContext) -> Option<Self> {
        let has = |name| gl.supported_extensions().contains(name);
        let proc = |name| egl.instance.get_proc_address(name);
        if !has(EXTENSION) {
            return None;
        }
        let plain = proc("glFramebufferTextureMultiviewOVR")?;
        let multisample = has(MSAA_EXTENSION)
            .then(|| proc("glFramebufferTextureMultisampleMultiviewOVR"))
            .flatten();
        // SAFETY: the extensions define these signatures.
        unsafe {
            Some(Self {
                plain: std::mem::transmute(plain),
                multisample: multisample.map(|proc| std::mem::transmute(proc)),
            })
        }
    }
}

/// One swapchain image's framebuffers.
struct Image {
    /// Draws into both layers at once.
    both: glow::Framebuffer,
    /// One layer each, to read an eye back.
    eyes: [glow::Framebuffer; 2],
    depth: glow::Texture,
}

pub struct SharedTarget {
    pub swapchain: xr::Swapchain<xr::OpenGlEs>,
    textures: Vec<u32>,
    images: Vec<Image>,
    attach: Attach,
    samples: u32,
    pub capture_supported: bool,
    pub width: u32,
    pub height: u32,
}

impl SharedTarget {
    /// `None`, logged, when this headset can't: the eyes' own targets remain.
    pub fn new(
        gl: &glow::Context,
        egl: &EglContext,
        session: &xr::Session<xr::OpenGlEs>,
        views: &[xr::ViewConfigurationView],
    ) -> Option<Self> {
        let size = |v: &xr::ViewConfigurationView| {
            (v.recommended_image_rect_width, v.recommended_image_rect_height)
        };
        let (Some(attach), [left, right]) = (Attach::load(gl, egl), views) else {
            log::warn!("multiview unavailable: needs {EXTENSION} and two views");
            return None;
        };
        if size(left) != size(right) {
            log::warn!("multiview unavailable: the eyes differ in size");
            return None;
        }
        let (width, height) = size(left);
        let created = create_swapchain(session, left, 2)
            .and_then(|(swapchain, capture)| Ok((swapchain.enumerate_images()?, swapchain, capture)));
        let (textures, swapchain, capture_supported) = match created {
            Ok(created) => created,
            Err(error) => {
                log::warn!("multiview unavailable: two-layer swapchain: {error}");
                return None;
            }
        };
        let mut target = Self {
            swapchain,
            textures,
            images: Vec::new(),
            attach,
            samples: 1,
            capture_supported,
            width,
            height,
        };
        target.set_samples(gl, 1, None);
        (!target.images.is_empty()).then_some(target)
    }

    /// Whether it can stand in for eye targets of `eye_samples`: never at the
    /// cost of the game's `Xr.msaa`.
    pub fn matches(&self, eye_samples: u32) -> bool {
        !self.images.is_empty() && (self.samples > 1) == (eye_samples > 1)
    }

    fn release(&mut self, gl: &glow::Context) {
        for image in self.images.drain(..) {
            unsafe {
                for fbo in [image.both, image.eyes[0], image.eyes[1]] {
                    gl.delete_framebuffer(fbo);
                }
                gl.delete_texture(image.depth);
            }
        }
    }

    /// Rebuild the framebuffers at `requested` samples, as `EyeTarget` does.
    /// Left with none, logged, when the driver takes them at no sample count.
    pub fn set_samples(&mut self, gl: &glow::Context, requested: u32, msrtt: Option<Msrtt>) {
        self.release(gl);
        let multisample = self.attach.multisample.zip(msrtt).filter(|_| requested > 1);
        let samples = multisample.map_or(1, |(_, msrtt)| requested.min(msrtt.max_samples));
        for &texture in &self.textures {
            let color = glow::NativeTexture(std::num::NonZeroU32::new(texture).unwrap());
            unsafe {
                let depth = gl.create_texture().expect("depth texture");
                gl.bind_texture(glow::TEXTURE_2D_ARRAY, Some(depth));
                gl.tex_storage_3d(
                    glow::TEXTURE_2D_ARRAY,
                    1,
                    glow::DEPTH24_STENCIL8,
                    self.width as i32,
                    self.height as i32,
                    2,
                );
                gl.bind_texture(glow::TEXTURE_2D_ARRAY, None);

                let both = gl.create_framebuffer().expect("fbo");
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(both));
                for (attachment, texture) in [
                    (glow::COLOR_ATTACHMENT0, texture),
                    (glow::DEPTH_STENCIL_ATTACHMENT, depth.0.get()),
                ] {
                    match multisample {
                        Some((attach, _)) => {
                            attach(glow::FRAMEBUFFER, attachment, texture, 0, samples as i32, 0, 2)
                        }
                        None => (self.attach.plain)(glow::FRAMEBUFFER, attachment, texture, 0, 0, 2),
                    }
                }
                let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
                // A refused depth attachment leaves a complete, depthless target.
                let attached = [glow::COLOR_ATTACHMENT0, glow::DEPTH_ATTACHMENT, glow::STENCIL_ATTACHMENT]
                    .into_iter()
                    .all(|attachment| {
                        gl.get_framebuffer_attachment_parameter_i32(
                            glow::FRAMEBUFFER,
                            attachment,
                            glow::FRAMEBUFFER_ATTACHMENT_OBJECT_TYPE,
                        ) != glow::NONE as i32
                    });
                let eyes = [0, 1].map(|layer| {
                    let fbo = gl.create_framebuffer().expect("fbo");
                    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
                    gl.framebuffer_texture_layer(
                        glow::FRAMEBUFFER,
                        glow::COLOR_ATTACHMENT0,
                        Some(color),
                        0,
                        layer,
                    );
                    fbo
                });
                gl.bind_framebuffer(glow::FRAMEBUFFER, None);
                self.images.push(Image { both, eyes, depth });
                if status != glow::FRAMEBUFFER_COMPLETE || !attached {
                    log::warn!("multiview framebuffer refused at {samples}x MSAA: 0x{status:x}, attached: {attached}");
                    self.release(gl);
                    if samples > 1 {
                        self.set_samples(gl, requested, None);
                    }
                    return;
                }
            }
        }
        self.samples = samples;
    }

    /// Acquire the next image, `draw` both eyes into it, and with `capture`
    /// read each back.
    pub fn draw(
        &mut self,
        gl: &glow::Context,
        draw: impl FnOnce(),
        capture: Option<&mut Vec<Vec<u8>>>,
    ) -> Result<(), String> {
        let index = self.swapchain.acquire_image().expect("acquire") as usize;
        self.swapchain.wait_image(xr::Duration::INFINITE).expect("wait image");
        let image = &self.images[index];
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(image.both));
            gl.disable(glow::SCISSOR_TEST);
            gl.enable(glow::DEPTH_TEST);
        }
        draw();
        let mut read = Ok(());
        if let Some(captured) = capture {
            for eye in image.eyes {
                let pixels = unsafe {
                    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(eye));
                    functor_runtime_common::frame_capture::read_bound_framebuffer_rgba(
                        gl,
                        self.width,
                        self.height,
                    )
                };
                match pixels {
                    Ok(pixels) => captured.push(pixels),
                    Err(error) => read = Err(error),
                }
            }
        }
        unsafe { gl.bind_framebuffer(glow::FRAMEBUFFER, None) };
        self.swapchain.release_image().expect("release image");
        read
    }
}
