#![cfg_attr(feature = "strict", deny(warnings))]

//! The desktop runtime, as a library.
//!
//! Post-E3 there is a single `functor` binary: the CLI (`cli/`) drives this
//! crate's [`run`] IN-PROCESS for `functor run/develop native`, instead of
//! spawning a separate `functor-runner` process. [`run`] owns the GLFW/OpenGL
//! window + the game loop and must be called on the main thread (see its docs).
//!
//! The game **producers** (`game`/`functor_lang_game`) stay public modules; no
//! crate outside this one constructs them today.

pub mod game;
pub mod functor_lang_game;

// The run loop and its supporting modules pull native-only deps (glfw, tokio,
// reqwest, rodio, …) declared under this crate's
// `cfg(not(wasm32))` target section, so they are gated to native builds. The
// wasm-visible surface stays exactly `game` + `functor_lang_game` (the producers).
#[cfg(not(target_arch = "wasm32"))]
mod asset_watch;
#[cfg(not(target_arch = "wasm32"))]
mod audio;
#[cfg(not(target_arch = "wasm32"))]
mod debug_server;
#[cfg(not(target_arch = "wasm32"))]
mod failure_recorder;
#[cfg(not(target_arch = "wasm32"))]
mod desktop_gamepad;
#[cfg(not(target_arch = "wasm32"))]
mod desktop_xr_emulator;
#[cfg(not(target_arch = "wasm32"))]
mod mirror_game;
#[cfg(not(target_arch = "wasm32"))]
mod mic;
#[cfg(not(target_arch = "wasm32"))]
mod net_dispatch;
#[cfg(not(target_arch = "wasm32"))]
mod replay_game;
#[cfg(not(target_arch = "wasm32"))]
mod run;
// The blitz-backed HTML/CSS webview overlay (native-only: the wasm runtime
// renders the same tree as a real DOM overlay instead). `pub` for the
// headless render test in tests/.
#[cfg(not(target_arch = "wasm32"))]
pub mod webview_overlay;
// The GLFW→blitz keyboard lowering for the webview overlay (native text
// input): the plain-data key type crossing the worker channel + its mapping.
#[cfg(not(target_arch = "wasm32"))]
mod webview_keys;
#[cfg(not(target_arch = "wasm32"))]
mod thread_qos;
#[cfg(target_os = "macos")]
mod background;
#[cfg(not(target_arch = "wasm32"))]
mod xreal;

#[cfg(not(target_arch = "wasm32"))]
pub use run::{run, write_failure, Args};

// The remote-asset fetcher install, re-exported for the end-to-end test in
// tests/remote_assets.rs (the run loops install it themselves).
#[cfg(not(target_arch = "wasm32"))]
pub use net_dispatch::install_remote_asset_fetcher;
