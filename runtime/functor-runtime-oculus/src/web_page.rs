//! `Frame.withWebPage`: a live web page on a render target, by the system's
//! WebView. Each page is a WebView in a `Presentation` on a private
//! `VirtualDisplay`, whose surface is a `SurfaceTexture` of our GL context;
//! a new frame is copied into the target's texture. All JNI on framework
//! classes: the APK has no Java of its own.
//!
//! The WebView lives on the Java main thread; the texture on the XR thread.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use android_activity::AndroidApp;
use functor_runtime_common::color_space::SRGB_DECODE_GLSL;
use functor_runtime_common::web_page::{PagePointer, PointerEvent};
use functor_runtime_common::{SceneContext, WebPagePass};
use glow::HasContext;
use jni::objects::JObject;
use jni::refs::Global;
use jni::{jni_sig, jni_str, Env, JValue};

use crate::battery::app_context;

const TEXTURE_EXTERNAL_OES: u32 = 0x8D65;
/// 1.5 device pixels per CSS pixel (160 is one), at zoom 1.
const DENSITY_DPI: f32 = 240.0;
/// A page no frame declares goes after this long.
const KEPT: Duration = Duration::from_secs(5);
/// Once a page has content, a paint or two may still be blank.
const BLANK: Duration = Duration::from_millis(100);
/// A page still without content after this long shows anyway.
const PATIENCE: Duration = Duration::from_secs(5);
/// Pages at most; more than this show their stand-ins.
const MOST: usize = 3;

type Object = Global<JObject<'static>>;

/// What the main thread made, for it alone to use.
struct View {
    web: Object,
    presentation: Object,
    display: Object,
    /// When the finger went down (its events all carry it).
    down: i64,
}

struct Page {
    url: String,
    size: (u32, u32),
    texture: glow::Texture,
    surface_texture: Object,
    surface: Object,
    view: Arc<Mutex<Option<View>>>,
    /// Set by the main thread when the view could not be made.
    broken: Arc<AtomicBool>,
    pointer: PagePointer,
    /// The display's density: the zoom.
    dpi: i32,
    /// Page pixels a wheel notch scrolls: the WebView keeps the density it
    /// opened at, whatever the zoom since.
    notch: f32,
    /// Back, forward and reload, as last declared.
    keys: [bool; 3],
    /// The newest frame's timestamp; 0 before the first.
    painted: i64,
    /// Whether the target holds the newest frame.
    shown: bool,
    /// When the main thread first saw the page have content: a WebView paints blank white before.
    filled: Arc<OnceLock<Instant>>,
    /// When it opened, or last resumed.
    opened: Instant,
    declared: Instant,
}

/// Frame costs since the last log line.
#[derive(Default)]
struct Stats {
    since: Option<Instant>,
    frames: u32,
    painted: u32,
    spent: Duration,
    worst: Duration,
}

pub struct WebPages {
    app: AndroidApp,
    gl: Arc<glow::Context>,
    program: glow::Program,
    vao: glow::VertexArray,
    pages: HashMap<String, Page>,
    /// Pages that could not open: (target, url), not tried again.
    failed: HashSet<(String, String)>,
    /// The last frame drawn, and whether the pages are paused.
    last: Option<Instant>,
    paused: bool,
    stats: Stats,
}

const VERTEX: &str = "#version 300 es
uniform mat4 uTransform;
out vec2 vUv;
void main() {
    vec2 at = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
    vUv = (uTransform * vec4(at, 0.0, 1.0)).xy;
    gl_Position = vec4(at * 2.0 - 1.0, 0.0, 1.0);
}";

// The page's texels are sRGB bytes sampled raw; the target encodes on write.
// `SRGB_DECODE_GLSL` goes between the two.
const FRAGMENT_HEAD: &str = "#version 300 es
#extension GL_OES_EGL_image_external_essl3 : require
precision highp float;
";
const FRAGMENT: &str = "
uniform samplerExternalOES uPage;
in vec2 vUv;
out vec4 color;
void main() {
    color = vec4(functorSrgbToLinear(texture(uPage, vUv).rgb), 1.0);
}";

impl WebPages {
    pub fn new(app: AndroidApp, gl: Arc<glow::Context>) -> Result<Self, String> {
        unsafe {
            let program = gl.create_program()?;
            let fragment = [FRAGMENT_HEAD, SRGB_DECODE_GLSL, FRAGMENT].concat();
            for (kind, source) in [(glow::VERTEX_SHADER, VERTEX), (glow::FRAGMENT_SHADER, &fragment)] {
                let shader = gl.create_shader(kind)?;
                gl.shader_source(shader, source);
                gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader) {
                    return Err(gl.get_shader_info_log(shader));
                }
                gl.attach_shader(program, shader);
                gl.delete_shader(shader);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                return Err(gl.get_program_info_log(program));
            }
            let vao = gl.create_vertex_array()?;
            Ok(Self {
                app,
                gl,
                program,
                vao,
                pages: HashMap::new(),
                failed: HashSet::new(),
                last: None,
                paused: false,
                stats: Stats::default(),
            })
        }
    }

    /// Bring the open pages to what the frame declares, and each new paint
    /// into its target. Once a frame, before the eyes, on the XR thread.
    pub fn render(&mut self, scene: &SceneContext, declared: &[WebPagePass], hz: f32) {
        let started = Instant::now();
        self.pause(false);
        // At most a tenth of a second: a stall is not a long scroll.
        let elapsed = self.last.map_or(Duration::ZERO, |last| started - last).min(Duration::from_millis(100));
        self.last = Some(started);
        let mut live = HashSet::new();
        let mut seen = HashSet::new();
        for pass in declared {
            let id = &pass.target.id;
            // The first declaration wins, as for the other target passes.
            if !seen.insert(id.as_str()) {
                scene.warn_once(
                    &format!("duplicate-web:{id}"),
                    &format!("[web page] \"{id}\" is declared more than once in a frame — only the first is shown"),
                );
                continue;
            }
            let size = (pass.target.width.max(1), pass.target.height.max(1));
            if self.pages.get(id).is_some_and(|p| p.broken.load(SeqCst)) {
                self.failed.insert((id.clone(), self.pages[id].url.clone()));
                self.close(id);
            }
            if self.pages.get(id).is_some_and(|p| p.url != pass.url || p.size != size) {
                self.close(id);
            }
            let dpi = density(pass.zoom);
            if !self.pages.contains_key(id) {
                let key = (id.clone(), pass.url.clone());
                if self.failed.contains(&key) {
                    continue;
                }
                if self.pages.len() >= MOST {
                    // One no longer declared makes room before its time.
                    let unused = |id: &String| !declared.iter().any(|d| d.target.id == *id);
                    let Some(old) = self.pages.keys().find(|id| unused(id)).cloned() else { continue };
                    self.close(&old);
                }
                match self.open(&pass.url, size, dpi, hz) {
                    Ok(page) => {
                        log::info!("web page: opening on {id} at {}x{}", size.0, size.1);
                        self.pages.insert(id.clone(), page);
                    }
                    Err(e) => {
                        log::error!("web page: cannot open on {id}: {e}");
                        self.failed.insert(key);
                        continue;
                    }
                }
            }
            let page = self.pages.get_mut(id).expect("just opened");
            page.declared = started;
            zoom(&self.app, page, dpi);
            steer(&self.app, page, [pass.back, pass.forward, pass.reload]);
            // Nobody taps a page they can't see yet.
            let at = pass.pointer.filter(|_| page.shown);
            point(&self.app, page, at, pass.pressed, pass.scroll * elapsed.as_secs_f32());
            if page.opened.elapsed() > PATIENCE {
                page.filled.get_or_init(Instant::now);
            }
            if page.filled.get().is_none() {
                look(&self.app, page);
            }
            match latest(page) {
                Ok(Some(_)) if page.filled.get().is_none_or(|at| at.elapsed() < BLANK) => {}
                Ok(Some(transform)) => {
                    self.stats.painted += 1;
                    draw(&self.gl, self.program, self.vao, scene, pass, page.texture, &transform);
                    page.shown = true;
                }
                Ok(None) => {}
                Err(e) => log::warn!("web page: no frame on {id}: {e}"),
            }
            if page.shown {
                live.insert(id.clone());
            }
        }
        // Off its target, a page must be copied again when it comes back.
        for (id, page) in &mut self.pages {
            page.shown &= live.contains(id);
            if page.declared != started {
                // Hidden: a finger on it lets go without a tap.
                point(&self.app, page, None, true, 0.0);
            }
        }
        scene.set_web_page_targets(live);
        let gone: Vec<String> = self
            .pages
            .iter()
            .filter(|(_, p)| started.duration_since(p.declared) > KEPT)
            .map(|(id, _)| id.clone())
            .collect();
        for id in gone {
            self.close(&id);
        }
        self.measure(started);
    }

    /// Stop the pages' animations, video and scripts while nobody sees them
    /// (the headset off or asleep); [`render`](Self::render) resumes them.
    pub fn pause(&mut self, paused: bool) {
        if std::mem::replace(&mut self.paused, paused) == paused {
            return;
        }
        self.last = None;
        for page in self.pages.values_mut() {
            page.opened = Instant::now(); // time paused isn't time to load
            let view = page.view.clone();
            on_main(&self.app, "pause", move |env, _| {
                if let Some(view) = view.lock().unwrap().as_ref() {
                    // The timers' are every WebView's at once; `onPause` alone leaves scripts running.
                    let methods = if paused {
                        [jni_str!("onPause"), jni_str!("pauseTimers")]
                    } else {
                        [jni_str!("resumeTimers"), jni_str!("onResume")]
                    };
                    for method in methods {
                        env.call_method(&view.web, method, jni_sig!("()V"), &[])?;
                    }
                }
                Ok(())
            });
        }
    }

    fn open(&self, url: &str, (width, height): (u32, u32), dpi: i32, hz: f32) -> Result<Page, String> {
        let (vm, _) = app_context().ok_or("no application context")?;
        let texture = unsafe { self.gl.create_texture()? };
        let made = vm.attach_current_thread(|env| -> jni::errors::Result<_> {
            // Detached, then attached to our texture in this thread's context.
            let st = env.new_object(
                jni_str!("android/graphics/SurfaceTexture"),
                jni_sig!("(Z)V"),
                &[JValue::Bool(false)],
            )?;
            env.call_method(
                &st,
                jni_str!("setDefaultBufferSize"),
                jni_sig!("(II)V"),
                &[JValue::Int(width as i32), JValue::Int(height as i32)],
            )?;
            env.call_method(
                &st,
                jni_str!("attachToGLContext"),
                jni_sig!("(I)V"),
                &[JValue::Int(texture.0.get() as i32)],
            )?;
            let surface = env.new_object(
                jni_str!("android/view/Surface"),
                jni_sig!("(Landroid/graphics/SurfaceTexture;)V"),
                &[JValue::Object(&st)],
            )?;
            Ok((env.new_global_ref(st)?, env.new_global_ref(&surface)?, env.new_global_ref(&surface)?))
        });
        let (surface_texture, surface, for_view) = match made {
            Ok(made) => made,
            Err(e) => {
                unsafe { self.gl.delete_texture(texture) };
                return Err(e.to_string());
            }
        };
        let (view, broken) = (Arc::new(Mutex::new(None)), Arc::new(AtomicBool::new(false)));
        let (slot, address, failed) = (view.clone(), url.to_string(), broken.clone());
        on_main(&self.app, "open", move |env, context| {
            let shown = show(env, context, &for_view, &address, (width as i32, height as i32), dpi, hz);
            failed.store(shown.is_err(), SeqCst);
            *slot.lock().unwrap() = Some(shown?);
            Ok(())
        });
        Ok(Page {
            url: url.to_string(),
            size: (width, height),
            texture,
            surface_texture,
            surface,
            view,
            broken,
            pointer: PagePointer::default(),
            dpi,
            notch: NOTCH * dpi as f32 / 160.0,
            keys: [true; 3], // one held as the page opens does nothing
            painted: 0,
            shown: false,
            filled: Arc::default(),
            opened: Instant::now(),
            declared: Instant::now(),
        })
    }

    /// Close every page: nothing else ends their scripts if the process outlives the runtime.
    pub fn close_all(&mut self) {
        for id in self.pages.keys().cloned().collect::<Vec<_>>() {
            self.close(&id);
        }
    }

    fn close(&mut self, id: &str) {
        let Some(page) = self.pages.remove(id) else { return };
        log::info!("web page: closing on {id}");
        unsafe { self.gl.delete_texture(page.texture) };
        let Page { view, surface, surface_texture, .. } = page;
        // After the open queued before it, so there is a view to take.
        on_main(&self.app, "close", move |env, _| {
            if let Some(view) = view.lock().unwrap().take() {
                env.call_method(&view.presentation, jni_str!("dismiss"), jni_sig!("()V"), &[])?;
                env.call_method(&view.web, jni_str!("destroy"), jni_sig!("()V"), &[])?;
                env.call_method(&view.display, jni_str!("release"), jni_sig!("()V"), &[])?;
            }
            env.call_method(&surface, jni_str!("release"), jni_sig!("()V"), &[])?;
            env.call_method(&surface_texture, jni_str!("release"), jni_sig!("()V"), &[])?;
            Ok(())
        });
    }

    /// Every 5 s with a page open: its paint rate and what it costs here.
    fn measure(&mut self, started: Instant) {
        let now = Instant::now();
        let stats = &mut self.stats;
        if self.pages.is_empty() {
            *stats = Stats::default();
            return;
        }
        let since = *stats.since.get_or_insert(started);
        stats.frames += 1;
        stats.spent += now - started;
        stats.worst = stats.worst.max(now - started);
        let span = now - since;
        if span >= Duration::from_secs(5) {
            log::info!(
                "web page: {} open, {:.0} paints/s, {:.2} ms/frame CPU here (worst {:.2}), {:.0} frames/s",
                self.pages.len(),
                stats.painted as f32 / span.as_secs_f32(),
                stats.spent.as_secs_f32() * 1000.0 / stats.frames as f32,
                stats.worst.as_secs_f32() * 1000.0,
                stats.frames as f32 / span.as_secs_f32(),
            );
            *stats = Stats::default();
        }
    }
}

/// Run `work` on the Java main thread, where a WebView must be used.
fn on_main(
    app: &AndroidApp,
    what: &'static str,
    work: impl FnOnce(&mut Env, &JObject<'static>) -> jni::errors::Result<()> + Send + 'static,
) {
    app.run_on_java_main_thread(Box::new(move || {
        let Some((vm, context)) = app_context() else { return };
        if let Err(e) = vm.attach_current_thread(|env| work(env, context)) {
            log::error!("web page: {what} failed: {e}");
        }
    }));
}

/// `work` on the page's view, on the main thread; nothing if it has none.
fn on_view(
    app: &AndroidApp,
    page: &Page,
    what: &'static str,
    work: impl FnOnce(&mut Env, &mut View) -> jni::errors::Result<()> + Send + 'static,
) {
    let view = page.view.clone();
    on_main(app, what, move |env, _| {
        let mut view = view.lock().unwrap();
        let Some(view) = view.as_mut() else { return Ok(()) };
        work(env, view)
    });
}

/// A WebView filling a display of its own that draws to `surface`. Needs
/// Android 14, for the display's refresh rate.
fn show(
    env: &mut Env,
    context: &JObject,
    surface: &JObject,
    url: &str,
    (width, height): (i32, i32),
    dpi: i32,
    hz: f32,
) -> jni::errors::Result<View> {
    let service = env.new_string("display")?;
    let manager = env
        .call_method(
            context,
            jni_str!("getSystemService"),
            jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;"),
            &[JValue::Object(&service)],
        )?
        .l()?;
    let name = env.new_string("functor-web-page")?;
    // PRESENTATION | OWN_CONTENT_ONLY: private to this app, no permission needed.
    let flags = 2 | 8;
    // Asked for the headset's rate (Android 14's config), or it is 60 Hz.
    let builder = env.new_object(
        jni_str!("android/hardware/display/VirtualDisplayConfig$Builder"),
        jni_sig!("(Ljava/lang/String;III)V"),
        &[JValue::Object(&name), JValue::Int(width), JValue::Int(height), JValue::Int(dpi)],
    )?;
    for (method, sig, value) in [
        (jni_str!("setFlags"), jni_sig!("(I)Landroid/hardware/display/VirtualDisplayConfig$Builder;"), JValue::Int(flags)),
        (jni_str!("setSurface"), jni_sig!("(Landroid/view/Surface;)Landroid/hardware/display/VirtualDisplayConfig$Builder;"), JValue::Object(surface)),
        (jni_str!("setRequestedRefreshRate"), jni_sig!("(F)Landroid/hardware/display/VirtualDisplayConfig$Builder;"), JValue::Float(hz)),
    ] {
        env.call_method(&builder, method, sig, &[value])?;
    }
    let config = env
        .call_method(&builder, jni_str!("build"), jni_sig!("()Landroid/hardware/display/VirtualDisplayConfig;"), &[])?
        .l()?;
    let display = env
        .call_method(
            &manager,
            jni_str!("createVirtualDisplay"),
            jni_sig!("(Landroid/hardware/display/VirtualDisplayConfig;)Landroid/hardware/display/VirtualDisplay;"),
            &[JValue::Object(&config)],
        )?
        .l()?;
    let shown = show_on(env, context, &display, url);
    if shown.is_err() {
        env.call_method(&display, jni_str!("release"), jni_sig!("()V"), &[])?;
    }
    shown
}

fn show_on(env: &mut Env, context: &JObject, display: &JObject, url: &str) -> jni::errors::Result<View> {
    let screen =
        env.call_method(display, jni_str!("getDisplay"), jni_sig!("()Landroid/view/Display;"), &[])?.l()?;
    let presentation = env.new_object(
        jni_str!("android/app/Presentation"),
        jni_sig!("(Landroid/content/Context;Landroid/view/Display;)V"),
        &[JValue::Object(context), JValue::Object(&screen)],
    )?;
    let inside = env
        .call_method(&presentation, jni_str!("getContext"), jni_sig!("()Landroid/content/Context;"), &[])?
        .l()?;
    let web = env.new_object(
        jni_str!("android/webkit/WebView"),
        jni_sig!("(Landroid/content/Context;)V"),
        &[JValue::Object(&inside)],
    )?;
    let settings = env
        .call_method(&web, jni_str!("getSettings"), jni_sig!("()Landroid/webkit/WebSettings;"), &[])?
        .l()?;
    env.call_method(&settings, jni_str!("setJavaScriptEnabled"), jni_sig!("(Z)V"), &[JValue::Bool(true)])?;
    env.call_method(&settings, jni_str!("setDomStorageEnabled"), jni_sig!("(Z)V"), &[JValue::Bool(true)])?;
    // Without a client, a link opens the system's browser.
    let client = env.new_object(jni_str!("android/webkit/WebViewClient"), jni_sig!("()V"), &[])?;
    env.call_method(
        &web,
        jni_str!("setWebViewClient"),
        jni_sig!("(Landroid/webkit/WebViewClient;)V"),
        &[JValue::Object(&client)],
    )?;
    env.call_method(
        &presentation,
        jni_str!("setContentView"),
        jni_sig!("(Landroid/view/View;)V"),
        &[JValue::Object(&web)],
    )?;
    env.call_method(&presentation, jni_str!("show"), jni_sig!("()V"), &[])?;
    // A runtime that ended asleep left every WebView's timers paused.
    env.call_method(&web, jni_str!("resumeTimers"), jni_sig!("()V"), &[])?;
    let address = env.new_string(url)?;
    env.call_method(&web, jni_str!("loadUrl"), jni_sig!("(Ljava/lang/String;)V"), &[JValue::Object(&address)])?;
    let accelerated =
        env.call_method(&web, jni_str!("isHardwareAccelerated"), jni_sig!("()Z"), &[])?.z()?;
    log::info!("web page: loading, hardware accelerated: {accelerated}");
    Ok(View {
        web: env.new_global_ref(web)?,
        presentation: env.new_global_ref(presentation)?,
        display: env.new_global_ref(display)?,
        down: 0,
    })
}

// MotionEvent's actions, and InputDevice's sources for them.
const DOWN: i32 = 0;
const UP: i32 = 1;
const MOVE: i32 = 2;
const CANCEL: i32 = 3;
const HOVER_MOVE: i32 = 7;
const SCROLL: i32 = 8;
const HOVER_ENTER: i32 = 9;
const HOVER_EXIT: i32 = 10;
const TOUCHSCREEN: i32 = 0x1002;
const MOUSE: i32 = 0x2002;
/// What a wheel notch scrolls, in dp (Android's default).
const NOTCH: f32 = 64.0;

fn density(zoom: f32) -> i32 {
    (DENSITY_DPI * zoom).round().clamp(60.0, 1200.0) as i32
}

/// Whether the page has content yet.
fn look(app: &AndroidApp, page: &Page) {
    let filled = page.filled.clone();
    on_view(app, page, "look", move |env, view| {
        let high = env.call_method(&view.web, jni_str!("getContentHeight"), jni_sig!("()I"), &[])?.i()?;
        if high > 0 {
            filled.get_or_init(Instant::now);
        }
        Ok(())
    });
}

/// The page laid out again at another density: a browser's zoom.
fn zoom(app: &AndroidApp, page: &mut Page, dpi: i32) {
    if std::mem::replace(&mut page.dpi, dpi) == dpi {
        return;
    }
    let (width, height) = page.size;
    on_view(app, page, "zoom", move |env, view| {
        env.call_method(
            &view.display,
            jni_str!("resize"),
            jni_sig!("(III)V"),
            &[JValue::Int(width as i32), JValue::Int(height as i32), JValue::Int(dpi)],
        )?;
        Ok(())
    });
}

/// Back, forward and reload, each once as it turns true.
fn steer(app: &AndroidApp, page: &mut Page, keys: [bool; 3]) {
    let were = std::mem::replace(&mut page.keys, keys);
    let methods = [jni_str!("goBack"), jni_str!("goForward"), jni_str!("reload")];
    for ((method, now), was) in methods.into_iter().zip(keys).zip(were) {
        if now && !was {
            on_view(app, page, "steer", move |env, view| {
                env.call_method(&view.web, method, jni_sig!("()V"), &[])?;
                Ok(())
            });
        }
    }
}

/// Pass on what the pointer did since last frame, the wheel `scroll` page
/// pixels down.
fn point(app: &AndroidApp, page: &mut Page, at: Option<[f32; 2]>, pressed: bool, scroll: f32) {
    let action = |event| match event {
        PointerEvent::Enter => HOVER_ENTER,
        PointerEvent::Hover => HOVER_MOVE,
        PointerEvent::Exit => HOVER_EXIT,
        PointerEvent::Down => DOWN,
        PointerEvent::Move => MOVE,
        PointerEvent::Up => UP,
        PointerEvent::Cancel => CANCEL,
    };
    let mut events: Vec<_> =
        page.pointer.step(at, pressed).into_iter().map(|(event, at)| (action(event), at, 0.0)).collect();
    if let Some(at) = at.filter(|_| scroll != 0.0) {
        // A wheel turned away from the user (+) scrolls up.
        events.push((SCROLL, at, -scroll / page.notch));
    }
    if events.is_empty() {
        return;
    }
    let (width, height) = page.size;
    on_view(app, page, "input", move |env, view| {
        for (action, [x, y], wheel) in events {
            send(env, view, action, (x * width as f32, y * height as f32), wheel)?;
        }
        Ok(())
    });
}

/// One MotionEvent to the page.
fn send(env: &mut Env, view: &mut View, action: i32, (x, y): (f32, f32), wheel: f32) -> jni::errors::Result<()> {
    let now = env
        .call_static_method(jni_str!("android/os/SystemClock"), jni_str!("uptimeMillis"), jni_sig!("()J"), &[])?
        .j()?;
    let touch = matches!(action, DOWN | MOVE | UP | CANCEL);
    if action == DOWN {
        view.down = now;
    }
    let properties = env.new_object(
        jni_str!("android/view/MotionEvent$PointerProperties"),
        jni_sig!("()V"),
        &[],
    )?;
    env.set_field(&properties, jni_str!("id"), jni_sig!("I"), JValue::Int(0))?;
    // TOOL_TYPE_FINGER, TOOL_TYPE_MOUSE.
    env.set_field(&properties, jni_str!("toolType"), jni_sig!("I"), JValue::Int(if touch { 1 } else { 3 }))?;
    let at = env.new_object(jni_str!("android/view/MotionEvent$PointerCoords"), jni_sig!("()V"), &[])?;
    env.set_field(&at, jni_str!("x"), jni_sig!("F"), JValue::Float(x))?;
    env.set_field(&at, jni_str!("y"), jni_sig!("F"), JValue::Float(y))?;
    env.set_field(&at, jni_str!("pressure"), jni_sig!("F"), JValue::Float(if touch { 1.0 } else { 0.0 }))?;
    // AXIS_VSCROLL.
    env.call_method(&at, jni_str!("setAxisValue"), jni_sig!("(IF)V"), &[JValue::Int(9), JValue::Float(wheel)])?;
    let properties =
        env.new_object_array(1, jni_str!("android/view/MotionEvent$PointerProperties"), &properties)?;
    let coords = env.new_object_array(1, jni_str!("android/view/MotionEvent$PointerCoords"), &at)?;
    let event = env
        .call_static_method(
            jni_str!("android/view/MotionEvent"),
            jni_str!("obtain"),
            jni_sig!("(JJII[Landroid/view/MotionEvent$PointerProperties;[Landroid/view/MotionEvent$PointerCoords;IIFFIIII)Landroid/view/MotionEvent;"),
            &[
                JValue::Long(if touch { view.down } else { now }),
                JValue::Long(now),
                JValue::Int(action),
                JValue::Int(1),
                JValue::Object(&properties),
                JValue::Object(&coords),
                JValue::Int(0),
                JValue::Int(0),
                JValue::Float(1.0),
                JValue::Float(1.0),
                JValue::Int(0),
                JValue::Int(0),
                JValue::Int(if touch { TOUCHSCREEN } else { MOUSE }),
                JValue::Int(0),
            ],
        )?
        .l()?;
    let method = if touch { jni_str!("dispatchTouchEvent") } else { jni_str!("dispatchGenericMotionEvent") };
    env.call_method(&view.web, method, jni_sig!("(Landroid/view/MotionEvent;)Z"), &[JValue::Object(&event)])?;
    env.call_method(&event, jni_str!("recycle"), jni_sig!("()V"), &[])?;
    Ok(())
}

/// Take the page's newest frame into its texture: its transform when there is
/// one the target doesn't show yet.
fn latest(page: &mut Page) -> jni::errors::Result<Option<[f32; 16]>> {
    let Some((vm, _)) = app_context() else { return Ok(None) };
    let (st, painted, shown) = (&page.surface_texture, page.painted, page.shown);
    let (stamp, transform) = vm.attach_current_thread(|env| -> jni::errors::Result<_> {
        env.call_method(st, jni_str!("updateTexImage"), jni_sig!("()V"), &[])?;
        let stamp = env.call_method(st, jni_str!("getTimestamp"), jni_sig!("()J"), &[])?.j()?;
        if stamp == 0 || (stamp == painted && shown) {
            return Ok((stamp, None));
        }
        let array = env.new_float_array(16)?;
        env.call_method(st, jni_str!("getTransformMatrix"), jni_sig!("([F)V"), &[JValue::Object(&array)])?;
        let mut transform = [0.0; 16];
        array.get_region(env, 0, &mut transform)?;
        Ok((stamp, Some(transform)))
    })?;
    page.painted = stamp;
    Ok(transform)
}

/// Copy the page's texture into its target.
fn draw(
    gl: &glow::Context,
    program: glow::Program,
    vao: glow::VertexArray,
    scene: &SceneContext,
    pass: &WebPagePass,
    texture: glow::Texture,
    transform: &[f32; 16],
) {
    let previous = unsafe { gl.get_parameter_framebuffer(glow::FRAMEBUFFER_BINDING) };
    scene.ensure_render_target(gl, &pass.target, [0.0; 3]);
    let Some((fbo, width, height)) = scene.render_target_write(&pass.target.id) else { return };
    let off = [glow::SCISSOR_TEST, glow::DEPTH_TEST, glow::BLEND, glow::CULL_FACE];
    unsafe {
        let were = off.map(|cap| gl.is_enabled(cap));
        off.iter().for_each(|cap| gl.disable(*cap));
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
        gl.viewport(0, 0, width as i32, height as i32);
        gl.use_program(Some(program));
        gl.uniform_matrix_4_f32_slice(
            gl.get_uniform_location(program, "uTransform").as_ref(),
            false,
            transform,
        );
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(TEXTURE_EXTERNAL_OES, Some(texture));
        gl.bind_vertex_array(Some(vao));
        gl.draw_arrays(glow::TRIANGLES, 0, 3);
        gl.bind_vertex_array(None);
        gl.bind_texture(TEXTURE_EXTERNAL_OES, None);
        gl.bind_framebuffer(glow::FRAMEBUFFER, previous);
        for (cap, on) in off.iter().zip(were) {
            if on {
                gl.enable(*cap);
            }
        }
    }
    scene.finish_render_target_write(gl, &pass.target.id);
}
