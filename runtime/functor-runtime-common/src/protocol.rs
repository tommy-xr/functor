//! The logic↔runtime protocol: the versioned contract between a game's pure
//! logic (today the Fable-generated F# dylib/wasm module; later any producer —
//! see `docs/functor-lang.md`, Track A) and the imperative runtime shells.
//!
//! Everything that crosses the boundary is enumerated here, split by whether it
//! crosses **as serializable data** (the protocol proper — language-neutral,
//! introspectable, what a second producer must speak), as **unversioned debug
//! text**, or **in-process only** (a same-binary handoff that is *not* yet part
//! of the data protocol). The tests below pin the wire shape of the data types;
//! changing one incompatibly is a protocol change and should bump [`PROTOCOL_VERSION`];
//! additive, defaulted fields don't.
//!
//! # Per-frame, runtime → logic
//!
//! - [`crate::FrameTime`] — `tts`/`dts` seconds.
//! - [`crate::InputSnapshot`] — sampled held/device state plus deterministic
//!   keyboard/mouse transitions, delivered once before each fixed step.
//! - Input events, as scalars: key code ([`crate::Key`] as `i32`) + down flag,
//!   mouse position (`i32` logical window/CSS coordinates), wheel delta
//!   (`i32`). The `Key` enum's
//!   **`i32` discriminants** are the wire representation on both sides
//!   (mirrored by F# `Input.ofKeyCode`) — inserting a variant mid-enum is a
//!   protocol break even though serde names don't change.
//! - [`crate::ui::UiEvent`] — an interaction on an interactive UI widget
//!   (slot-addressed; see docs/ui-interaction.md), delivered like the input
//!   scalars above.
//!
//! # Per-frame, logic → runtime
//!
//! - [`crate::Frame`] — a camera + [`crate::Scene3D`] + [`crate::Light`]s and
//!   ordered [`crate::SpriteLayer`]s; the value returned by `draw`, also
//!   serialized verbatim for `GET /scene`.
//! - [`crate::ui::View`] — the declarative UI tree (`emit_ui`).
//! - Drained command queues, each a JSON array over the boundary:
//!   [`crate::net::NetCommand`] (HTTP), [`crate::net::ConnCommand`]
//!   (connections), [`crate::audio::AudioCommand`] (one-shots).
//! - [`crate::audio::AudioScene`] — the desired soundscape, reconciled by the
//!   host against its live voices.
//!
//! # Async, runtime → logic (inbox pushes)
//!
//! - HTTP results: `(token, status, body)` / `(token, message)` scalars,
//!   matching [`crate::net::NetInbound`].
//! - Connection events: `(key, conn, text)` scalars; kinds as in
//!   `KeyedEvent::kind`.
//! - Audio one-shot completions: `token`.
//!
//! # Debug text (unversioned, human/LLM-facing — not protocol data)
//!
//! - `emit_state_debug` → `String`: a Rust-`Debug` pretty-print of the live
//!   model, surfaced as the `model` field of the debug server's `GET /state`.
//!   Free-form by design; consumers must not parse it. The PARSEABLE sibling
//!   is `state_json` → the v4 `model` field (see [`GameProducer::state_json`]).
//!
//! # In-process only (NOT part of the data protocol — known limitations)
//!
//! - [`crate::OpaqueState`] — the hot-reload state bundle is a `Box<dyn Any>`
//!   moved between dylib generations with a layout-compatibility assumption,
//!   not serialized data. It carries the **model only**: pending effects are
//!   deliberately dropped on reload (an `Http` effect's tagger is a closure
//!   into the old dylib and would dangle — see `getState` in
//!   `src/Functor.Game/Runtime.fs`). A data-native state representation is
//!   what makes state durable/inspectable across producers (`docs/functor-lang.md`,
//!   Track C).
//! - Effect *commands* cross as data (above); the producer holds any per-effect
//!   tagger/closure on its own side (the Functor Lang producer keeps them per session),
//!   so nothing closure-shaped crosses the boundary.
//! - Control signals with no payload: `init` and `quit`.

/// Version of the serialized logic↔runtime contract. Bump when the wire shape
/// of any type enumerated in this module changes incompatibly. Informational
/// for now — nothing transmits or checks it; [`GameProducer`] impls all speak
/// the current version.
///
/// Also: blend materials — the `MaterialDescription::Multiply` and
/// `Additive` variants (`Scene.multiply` / `additive` / `reflection`),
/// emitted only by them. `Additive.texture` (`Scene.additiveTexture`) is
/// omitted when absent.
///
/// Also: height fog — the `Fog::Height` variant (`Fog.height`) — and sky
/// gradients — `Frame.sky_zenith` (`Frame.withSkyGradient`), omitted when
/// absent. Other frames keep their shape.
///
/// Also: close-ups — `Frame.close_up` (`Frame.withCloseUp`), omitted when
/// absent, so other frames keep their shape.
///
/// Also: room occlusion — `Frame.room_occlusion` (`Frame.withRoomOcclusion`),
/// omitted when false, so other frames keep their shape.
///
/// Also: orthographic cameras — `Camera.ortho_half_height`
/// (`Camera3D.orthographic`), omitted when absent, so perspective cameras
/// keep their shape.
///
/// Also: per-subtree shadow casting — the `SceneObject::CastShadows` variant
/// (`Scene.castShadows`), emitted only by it.
///
/// Also: per-subtree daylight — the `SceneObject::Daylight` variant
/// (`Scene.daylight`), emitted only by it.
///
/// Also: resident subtrees — the `SceneObject::Resident` variant
/// (`Scene.keepResident`), emitted only by it.
///
/// Also: joint orientation — the `AnimExpr::Orient` variant (`Anim.orient`)
/// nested in `ModelDescription.animation`. Emitted only by that call, so
/// frames without it keep their shape.
///
/// Also: joint placement — the `AnimExpr::Place` variant (`Anim.place`),
/// emitted only by that call.
///
/// Also: portal culling — the `SceneObject::Cells` variant (`Scene.cells`
/// carries its cells and portals inline; `Scene.inCells` its cell ids).
/// Emitted only by those two, so frames without them keep their shape.
///
/// Also: lightmap layers — `layers` on a pixel texture (`Texture.atlas`
/// images with layers; omitted when none), the `TextureDescription::Layered`
/// variant (`Texture.withLayers`) and the `MeshOverride::Lightmap` model
/// override (`Scene.withLightmap`). Other frames keep their shape.
///
/// Also: instance paints — `paints` on the `Instanced` node
/// (`Scene.instancedPaint`: `{tint, glow}` per copy) and `glow` on a `Lit`
/// material, both omitted when absent, so other frames keep their shape.
/// Also: scene text — the `Shape::Text` variant (`Scene.text`,
/// `Scene.textBlock`) and the `SceneObject::Facing` variant
/// (`Scene.facing`), emitted only by them; `mono` on its layout
/// (`Scene.textMono`), omitted when false.
///
/// Also: openings onto another frame — `Frame.portals` (`Frame.withPortal`),
/// omitted when empty, and `Frame.portals_from` (`Frame.withPortalsFrom`),
/// omitted when absent, so other frames keep their shape. A portal's `there`
/// (`Frame.withPortalTo`) is omitted where both sides share coordinates.
///
/// v24: UI meters and disabled subtrees — the [`crate::ui::View`] variants
/// `Progress` (`Ui.progress`) and `Disabled` (`Ui.disabled(true, …)`). Trees
/// without them keep their v23 shape.
///
/// v23: fused rooms — `Frame.fused_room` (`Frame.withFusedRoom`), defaulted
/// and omitted when absent, so every other frame keeps its v22 shape.
///
/// v22: surface grids — `Frame.surface_grid` (`Frame.withSurfaceGrid`),
/// defaulted and omitted when absent, so every other frame keeps its v21
/// shape.
///
/// v21: stand-in room geometry — `Frame.stand_in_room`
/// (`Frame.withStandInRoom`), defaulted and omitted when absent, so every
/// other frame keeps its v20 shape.
///
/// Also: lightmaps — a static model's `lightmap` (`{texture, scale, floor}`,
/// omitted when absent) and `"baked": true` on `Light.baked` lights
/// (omitted when false, so other frames keep their shape).
///
/// Also: rigs — a `Model.rig` model is a skinned one that may carry `colors`
/// and `groups` (omitted when empty, so other skinned models keep their
/// shape). An older reader refuses one that does. A group's `layer` marks one
/// that adds to what is behind; a reader from before it draws an ordinary surface.
///
/// Also: static data models — `Model.static` data on the `ModelHandle::Data`
/// wire: `uvs2` and `groups` (omitted when empty), and no `joints`/
/// `weights`/`skeleton` (omitted when empty; a skinned model always has
/// them, so it keeps its v19 shape) and `"clips":[]`.
///
/// Also: model parts — `ModelDescription.parts`, one name list per
/// `Scene.modelParts` call (omitted when empty, so other models keep their
/// shape).
///
/// v20: pixel textures — the `TextureDescription::Data` variant, a
/// `Texture.fromPixels` texture carried inline as its RGBA8 pixels. Emitted
/// only by that constructor, so other frames keep their v19 shape. Like v19,
/// each node carries its own copy.
///
/// v19: data models — the `ModelHandle::Data` variant, a `Model.skinned`
/// model carried inline as its source data. Emitted only by `Scene.modelOf`,
/// so frames without one keep their v18 shape. Each node carries its own
/// copy, so N nodes sharing a model serialize it N times and read back as N
/// separate models (a replay uploads each). A model's `texture` is a
/// locator (`{"File": …}`), omitted when absent.
///
/// v18: passthrough frames — `Frame.passthrough` (`Frame.withPassthrough`),
/// defaulted and omitted when false, so every other frame keeps its v17 shape.
///
/// v17: triangle meshes — the `SceneObject::Geometry(Shape::Mesh)` variant,
/// carrying positions and index triples inline. Emitted by
/// `Solid.toScene` and `Scene.line`'s family, so frames without one keep their v16 shape.
///
/// v16: camera-facing billboards — the `SceneObject::Geometry(Shape::Billboard)`
/// variant (a unit quad whose local XY maps to the active pass's camera
/// right/up at draw time). Emitted only by `Scene.billboard`, so frames
/// without one keep their v15 shape.
///
/// v15: the touch device domain — [`crate::InputSnapshot::touch`], defaulted
/// (and omitted when absent) when decoding older samples, so retained
/// recordings remain readable.
///
/// v14: generalized scene instancing — the `SceneObject::Instanced` variant,
/// carrying a template subtree plus one compact channel record per copy
/// (position, quaternion rotation, per-axis scale, tint). Only scenes that
/// call `Scene.instanced` produce it; every other frame keeps its v13 shape.
///
/// v13: the gamepad device domain — [`crate::InputSnapshot::gamepad`],
/// defaulted (and omitted when absent) when decoding older samples, so
/// retained recordings remain readable.
///
/// v12: translucent subtrees — the `SceneObject::Opacity` variant (a v11 reader
/// cannot decode a frame carrying one). Only scenes that call `Scene.opacity`
/// produce it: full opacity is the identity, so every other frame keeps its
/// v11 shape.
///
/// v11: the `AnimExpr::Reach` two-bone IK variant nested in
/// `ModelDescription.animation`.
///
/// v10: logical mouse surface extent — `InputSnapshot.mouse.surface_width` /
/// `surface_height`, defaulted when decoding older samples.
///
/// v9: deterministic fixed-step keyboard/mouse transitions —
/// [`crate::InputSnapshot::pressed_keys`],
/// [`crate::InputSnapshot::released_keys`], and the pressed/released button
/// sets in [`crate::MouseSnapshot`]. The fields default when decoding v8
/// snapshots, so retained recordings remain readable.
///
/// v8: filled 2D shapes — the `SceneObject::Geometry(Shape::ConvexPolygon)`
/// variant, carrying its XY points inline. Emitted only by `Sprite.circle` /
/// `Sprite.polygon`, so frames without them keep their v7 shape.
///
/// v7: built-in textures — the `TextureDescription::Builtin` variant, carrying
/// a symbolic [`crate::scene3d::BuiltinTexture`] instead of a locator. Emitted
/// only by `Sprite.text`, so frames without text keep their v6 shape.
///
/// v6: heightmap terrain — the `SceneObject::Terrain` variant.
///
/// v5: sampled input — [`crate::InputSnapshot`] at the shell → producer seam.
///
/// v4: sprite atlas source rectangles and nearest/linear sampling — the
/// `MaterialDescription::SpriteTexture` variant.
///
/// v3: 2D sprite passes — `Frame.sprite_layers` (defaulted and omitted when
/// empty, so pre-v3 frames stay byte-compatible) and clamp-to-edge file texture
/// variants used by sprite images.
///
/// v2: `Asset.whilePending` — `ModelDescription.while_pending` (defaulted,
/// omitted when empty, so v1 frames read back and chainless frames stay v1-
/// shaped) and the `TextureDescription::FileWhilePending` variant (a v1
/// reader cannot decode a frame carrying one).
pub const PROTOCOL_VERSION: u32 = 24;

/// `POST /rewind {frame}`, numbered as [`GameProducer::state_frame`]: frame
/// `N` is recorded frame `N - 1`. Frame 0 (before any step) isn't recorded,
/// so like a frame outside the window it lands on the oldest one.
pub fn rewind_to_state_frame<G: GameProducer + ?Sized>(
    game: &mut G,
    frame: u64,
) -> Result<String, String> {
    game.rewind_scene_to(frame.saturating_sub(1))?;
    let landed = game.state_frame().unwrap_or(frame);
    Ok(if landed == frame {
        format!("rewound to frame {frame}")
    } else {
        format!("rewound to frame {landed} (requested {frame}, clamped to the recorded window)")
    })
}

/// `POST /seek {frame}`, numbered as [`GameProducer::state_frame`]: show
/// recorded frame `N - 1` without branching, clamped to the window like
/// [`rewind_to_state_frame`]. The shell pauses its clock on success.
pub fn seek_to_state_frame<G: GameProducer + ?Sized>(
    game: &mut G,
    frame: u64,
) -> Result<String, String> {
    game.seek_scene_to(frame.saturating_sub(1))?;
    let landed = game.state_frame().unwrap_or(frame);
    Ok(if landed == frame {
        format!("showing frame {frame}")
    } else {
        format!("showing frame {landed} (requested {frame}, clamped to the recorded window)")
    })
}

/// Have the next step let go of every key and mouse button the game still
/// thinks is down but isn't. A shell calls this before the first step after a
/// pause, seek or rewind: a key let go while paused, or held only in the frame
/// play resumes from, never sent its release.
///
/// `unseen` are the keys down whose press the game was not sent (pressed while
/// paused). Returns those it already believes in, for the shell to count as
/// held: holding W again carries on the walk.
pub fn release_stale_input<G: GameProducer + ?Sized>(
    game: &mut G,
    held_keys: &std::collections::BTreeSet<crate::Key>,
    held_buttons: crate::MouseButtons,
    unseen: &std::collections::BTreeSet<crate::Key>,
) -> Vec<crate::Key> {
    let told = game.held_input();
    let stale = told.held_keys.into_iter().filter(|key| !held_keys.contains(key));
    let (again, released): (Vec<_>, Vec<_>) = stale.partition(|key| unseen.contains(key));
    let keys = released
        .into_iter()
        .map(|key| crate::RecordedInput::Key { code: key as i32, is_down: false });
    let buttons = crate::MouseButton::ALL
        .into_iter()
        .filter(|b| told.mouse.buttons.is_down(*b) && !held_buttons.is_down(*b))
        .map(|b| crate::RecordedInput::MouseButton { button: b as i32, is_down: false });
    game.set_releases(keys.chain(buttons).collect());
    again
}

/// `GET /state`'s `clock`: `paused` and `paused_by` from the shell's clock,
/// the rest from the producer's recorder, numbered as
/// [`GameProducer::state_frame`].
pub fn clock_state<G: GameProducer + ?Sized>(
    game: &G,
    paused: bool,
    paused_by: Option<crate::debug_protocol::PausedBy>,
) -> crate::debug_protocol::ClockState {
    crate::debug_protocol::ClockState {
        paused,
        paused_by,
        recorded: game
            .scene_frame_range()
            .map(|(lo, hi)| crate::debug_protocol::RecordedFrames {
                oldest: lo + 1,
                newest: hi + 1,
            }),
        generation: game.scene_timeline_generation(),
        program_revision: game.scene_program_revision(),
    }
}

/// One recorded edge event as a timeline mark: `(kind, label)`. Sampled
/// snapshots and touches are not edge events here, so they mark nothing.
pub fn input_mark(input: &crate::RecordedInput) -> Option<(&'static str, String)> {
    use crate::RecordedInput;
    match input {
        RecordedInput::Key { code, is_down } => {
            let name = crate::Key::from_i32(*code)
                .map(|key| key.name())
                .unwrap_or_else(|| format!("key {code}"));
            let edge = if *is_down { "down" } else { "up" };
            Some((
                if *is_down { "key-down" } else { "key-up" },
                format!("{name} {edge}"),
            ))
        }
        RecordedInput::MouseMove { x, y } => Some(("mouse-move", format!("mouse move ({x}, {y})"))),
        RecordedInput::MouseWheel { delta } => {
            Some(("mouse-wheel", format!("mouse wheel {delta:+}")))
        }
        RecordedInput::MouseButton { button, is_down } => {
            let name = crate::MouseButton::from_i32(*button)
                .map(|b| b.name())
                .unwrap_or_else(|| format!("button {button}"));
            let edge = if *is_down { "down" } else { "up" };
            Some((
                if *is_down {
                    "mouse-button-down"
                } else {
                    "mouse-button-up"
                },
                format!("mouse {name} {edge}"),
            ))
        }
        RecordedInput::Touch { .. } | RecordedInput::Snapshot(_) => None,
        RecordedInput::UiEvent(event) => Some(("ui-input", format!("UI {event:?}"))),
        RecordedInput::WebviewEvent(event) => Some(("webview-input", format!("webview {event:?}"))),
    }
}

/// One recorded frame's marks, in order. Pointer-lock mouselook can record
/// several moves a frame; one mark (the last) still says "input here".
pub fn frame_marks(inputs: &[crate::RecordedInput]) -> Vec<(&'static str, String)> {
    let mut marks = Vec::new();
    let mut last_move = None;
    for input in inputs {
        if matches!(input, crate::RecordedInput::MouseMove { .. }) {
            last_move = Some(input);
        } else {
            marks.extend(input_mark(input));
        }
    }
    marks.extend(last_move.and_then(input_mark));
    marks
}

/// `GET /input-log?from=N`: the retained recorded steps from state frame `N`
/// on, numbered as [`GameProducer::state_frame`] (recorded frame `r` produced
/// state frame `r + 1`), each with the sampled snapshot it consumed and its
/// edge events as marks.
pub fn input_log<G: GameProducer + ?Sized>(game: &G, from: u64) -> crate::debug_protocol::InputLog {
    use crate::debug_protocol::{InputLog, InputLogStep, TimelineMark};
    let generation = game.scene_timeline_generation();
    let Some((lo, hi)) = game.scene_frame_range() else {
        return InputLog { generation, branches: game.scene_branches(), ..InputLog::default() };
    };
    let steps = (from.max(lo + 1)..=hi + 1)
        .filter_map(|frame| {
            let time = game.recorded_frame_time_at(frame - 1)?;
            let inputs = game.recorded_inputs_at(frame - 1);
            let marks = frame_marks(&inputs)
                .into_iter()
                .map(|(kind, label)| TimelineMark {
                    kind: kind.to_string(),
                    label,
                })
                .collect();
            let (snapshots, events): (Vec<_>, Vec<_>) = inputs
                .into_iter()
                .partition(|input| matches!(input, crate::RecordedInput::Snapshot(_)));
            let input = snapshots.into_iter().find_map(|input| match input {
                crate::RecordedInput::Snapshot(snapshot) => Some(*snapshot),
                _ => None,
            });
            Some(InputLogStep {
                frame,
                tts: time.tts,
                dts: time.dts,
                input,
                marks,
                events,
            })
        })
        .collect();
    InputLog {
        generation,
        branches: game.scene_branches(),
        oldest: lo + 1,
        newest: hi + 1,
        steps,
    }
}

/// The producer side of the protocol: one game logic instance as consumed by a
/// runtime shell's frame loop. Every method carries a payload enumerated in
/// this module's boundary doc (drains return JSON arrays, pushes take the
/// inbox scalars, `render` returns the [`crate::Frame`]).
///
/// Impls: the Functor Lang interpreter producers `FunctorLangGame` / `ReplayGame` (desktop)
/// and the shared `FunctorLangEmbeddedGame` (web + Quest, via a `ProducerPlatform`).
/// The seam exists so a producer can be swapped
/// without the shells knowing what language or pipeline produced the logic —
/// see `docs/functor-lang.md`, Track A2.
///
/// Some capabilities are shell-specific; producers for shells that lack them
/// implement the honest no-op (e.g. the web producer's `check_hot_reload` —
/// the browser reloads the whole page — and `audio_push_finished` — web
/// one-shots are fire-and-forget).
pub trait GameProducer {
    /// Poll for and apply a logic update (native dylib hot-reload). Shells
    /// with a reload path call this once per frame before anything else;
    /// shells without one (the web runtime — the browser reloads the whole
    /// page) may never call it.
    fn check_hot_reload(&mut self, frame_time: crate::FrameTime);

    /// Replace the game's logic from source text pushed over the wire — the
    /// network hot-reload path (a dev machine pushing to a runner on another
    /// device, e.g. a headset). Same semantics as the file-watch reload:
    /// the model is preserved, a broken push keeps the old program running.
    /// `Ok` carries a short status line for the pusher. The default is the
    /// honest refusal for producers whose logic isn't source-shaped
    /// (compiled dylibs, replays).
    fn reload_source(&mut self, _source: &str) -> Result<String, String> {
        Err("this producer does not support source reload (not an .fun game)".to_string())
    }

    /// Replace the game's logic from a full pushed FILE SET — `(path, source)`
    /// pairs, the entry first, then siblings (`file = module`). The multi-file
    /// sibling of [`GameProducer::reload_source`], for pushers that hold the
    /// whole project in memory (the web IDE) rather than editing one buffer
    /// over served files. Same semantics: model preserved, a broken push
    /// keeps the old program running.
    fn reload_project(&mut self, _files: &[(String, String)]) -> Result<String, String> {
        Err("this producer does not support project reload (not an .fun game)".to_string())
    }

    /// Load a complete pushed project as a NEW game. Unlike
    /// [`GameProducer::reload_project`], this takes the model from the new
    /// program's `init` and resets producer-owned runtime history. Device
    /// shells use it for their first project push; later edits use
    /// `reload_project` so the live model survives.
    fn load_project(&mut self, _files: &[(String, String)]) -> Result<String, String> {
        Err("this producer does not support project loading (not an .fun game)".to_string())
    }

    /// Start the running program over (`POST /reset`): the model is its
    /// `init` again, with the fresh runtime state of
    /// [`Self::load_project`] (physics world, effects, connections, a new
    /// history generation, the step errors). The code is kept; unchanged
    /// top-level values are reused as on a hot reload. Refused while a load
    /// is in flight.
    fn reset(&mut self) -> Result<String, String> {
        Err("this producer does not support reset (not an .fun game)".to_string())
    }

    /// [`Self::load_project`] off the frame thread where the producer can:
    /// a loading screen draws (and the running program pauses) until the
    /// new one is ready ([`Self::when_loaded`]). A link error returns at
    /// once. Default: load now.
    fn begin_load_project(&mut self, files: &[(String, String)]) -> Result<String, String> {
        self.load_project(files)
    }

    /// Whether a load is running off the frame thread.
    fn load_pending(&self) -> bool {
        false
    }

    /// Install the load running off the frame thread if it has landed, and
    /// tell its waiters. The shell calls it between frames, so it can
    /// restart its clock before the new game's first.
    fn poll_load(&mut self) {}

    /// Call `done` with the status of the load running off the frame
    /// thread once it lands; at once, with `Ok`, when none is.
    fn when_loaded(&mut self, done: LoadWaiter) {
        done(Ok("loaded".to_string()));
    }

    /// Adopt the same-file entry ROLE a project push declared, returning the
    /// role it replaced so a rejected push can put it back (see
    /// [`load_with_role`] / [`reload_with_role`], which both shells route their
    /// project pushes
    /// through). `None` — the default — is the honest answer for a producer
    /// with no role concept: the push's declaration is inapplicable, not
    /// merely equal to what was already there.
    ///
    /// A wire-driven session (the Quest APK under `functor run vr`) learns its
    /// role from the push rather than a command line, and a re-push may change
    /// it. Adopting it here, before the load, keeps the producers' invariant
    /// that the role is re-RESOLVED against each pushed program: an edit that
    /// renames or deletes the `module Server { … }` block fails loudly naming
    /// the block, and the old program keeps running.
    fn set_entry_role(
        &mut self,
        _role: crate::functor_lang_producer::EntryRole,
    ) -> Option<crate::functor_lang_producer::EntryRole> {
        None
    }

    /// The same-file entry role this producer is CURRENTLY running, if it has
    /// the concept. `reload_with_role` reads it to refuse a role change on the
    /// model-preserving push.
    fn entry_role(&self) -> Option<crate::functor_lang_producer::EntryRole> {
        None
    }

    /// The `.fun` sources the program is CURRENTLY running — `(path, source)`
    /// pairs, the entry first, project files only (no bundled prelude
    /// modules). The read half of the push routes above, serving
    /// `GET /project`: after a `reload_source`/`reload_project` push the
    /// running sources exist nowhere else, so a driver that wants to persist
    /// what it authored must ask the RUNTIME rather than copy a directory.
    /// `None` for producers whose logic is not source-shaped.
    fn project_sources(&self) -> Option<crate::debug_protocol::ProjectSources> {
        None
    }

    /// Rewind the whole scene — model AND physics world — to an earlier
    /// RENDERED frame, restoring both to the state they had at the end of that
    /// frame and branching the recorded future from there (docs/time-travel.md
    /// T1, the coupled seek). `Ok` carries a short status line; the default is
    /// the honest refusal for producers that don't record a model history.
    /// Shell-driven (the time-travel scrubber), not a game hook.
    fn rewind_scene_to(&mut self, _rendered_frame: u64) -> Result<String, String> {
        Err("this producer does not support scene rewind".to_string())
    }

    /// The newest recorded rendered frame — what the time-travel scrubber shows
    /// and rewinds relative to (docs/time-travel.md T1). `None` for producers
    /// that don't record a model history.
    fn current_scene_frame(&self) -> Option<u64> {
        None
    }

    /// `GET /state`'s `frame`: the recorded sim steps behind the state the
    /// scene shows — 0 before the first, `N` after the `N`th (while scrubbing,
    /// the scrubbed one's) — the number `POST /rewind` takes. `None` for
    /// producers that record no history; the shell counts its ticks instead.
    fn state_frame(&self) -> Option<u64> {
        None
    }

    /// The recorded rendered-frame window `(oldest, newest)` the scrubber can
    /// seek within (docs/time-travel.md T3). `None` if nothing is recorded.
    fn scene_frame_range(&self) -> Option<(u64, u64)> {
        None
    }

    /// Plain-data inputs recorded on one rendered frame. Timeline UIs use this
    /// to draw authoritative event markers from the replay log rather than from
    /// raw shell events that may have been discarded while paused.
    fn recorded_inputs_at(&self, _rendered_frame: u64) -> Vec<crate::RecordedInput> {
        Vec::new()
    }

    /// The clock one recorded rendered frame ran at (its `tts` after the
    /// step and its `dts`). `None` outside the recorded window, or for
    /// producers that don't record a model history.
    fn recorded_frame_time_at(&self, _rendered_frame: u64) -> Option<crate::FrameTime> {
        None
    }

    /// Revision of the authoritative recording generation. It changes when a
    /// destructive branch or reload can replace frame-indexed timeline data.
    fn scene_timeline_generation(&self) -> u64 {
        0
    }

    /// See [`crate::debug_protocol::InputLog::branches`].
    fn scene_branches(&self) -> Vec<u64> {
        Vec::new()
    }

    /// Successful loaded-program revision. Safe plain-data reloads intentionally
    /// leave `scene_timeline_generation` unchanged, but cached extrapolation must
    /// still invalidate because the code that computes the future changed.
    fn scene_program_revision(&self) -> u64 {
        0
    }

    /// The keys and mouse buttons the game was last told are down, at the
    /// frame the scene sits on. See [`release_stale_input`].
    fn held_input(&self) -> crate::InputSnapshot {
        crate::InputSnapshot::default()
    }

    /// Deliver these releases at the start of the next step that plays.
    fn set_releases(&mut self, _releases: Vec<crate::RecordedInput>) {}

    /// The recorded `tts` of the frame the scene currently sits on (the scrubbed
    /// frame while dragging, else the newest recorded frame). Shells read this to
    /// REBASE their [`crate::GameClock`] when a time-travel branch resumes — on a
    /// resume-from-scrub, after a seek, or after a `POST /rewind` — so play
    /// continues from the scrubbed scene time instead of snapping to wall-clock
    /// "now" (docs/time-travel.md). `None` for producers that don't record a
    /// model history.
    fn current_scene_tts(&self) -> Option<f64> {
        None
    }

    /// Forward-step the scene `divisions` fixed frames of `dt` seconds from
    /// `start_tts` and return the drawn [`crate::Frame`] for each, PAIRED with
    /// the division-boundary [`crate::FrameTime`] the frame was drawn at — the
    /// forward-ghosting trajectory preview (docs/time-travel.md T6d). The shell
    /// composites the returned frames into one image (chronophotography), so
    /// moving elements smear into a strobe of their future positions, and must
    /// render EACH frame at ITS paired time so render-time animation (the
    /// skinned-skeleton pose, sampled from the render pass's `tts`) advances
    /// through the strobe instead of freezing at the paused pose. Each frame
    /// carries its authored camera; the shell pins the observer view separately
    /// so frame introspection and camera-based culling remain truthful.
    ///
    /// `script_inputs` is the F2 forward-ghost-a-script mode (docs/time-travel.md
    /// F2): when `Some`, the ghost forward-steps from the current live model (the
    /// anchor) replaying THIS per-fine-step input slice instead of the recorder's
    /// own input log — so editing a constant and hot-reloading re-renders the
    /// scripted trajectory (the Bret-Victor "tweak a constant, see the arc" loop).
    /// When `None`, the T6d behavior: replay the recorder's recorded inputs after
    /// the fork point. The default is empty (no ghosting) for producers without a
    /// model history.
    fn ghost_frames(
        &self,
        _divisions: usize,
        _dt: f32,
        _start_tts: f64,
        _script_inputs: Option<&[Vec<crate::RecordedInput>]>,
    ) -> Vec<(crate::Frame, crate::FrameTime)> {
        Vec::new()
    }

    /// Reconstruct the RECORDED past over a window of `divisions` divisions,
    /// each `dt` seconds wide, ending at the currently selected frame — the
    /// backward trail (docs/time-travel.md T6e), and the mirror of
    /// [`Self::ghost_frames`]. Nothing is simulated: each frame is a recorded
    /// model redrawn at its recorded `tts` against its recorded physics world,
    /// so the backward side is fact, not projection.
    ///
    /// Frames come back NEAREST-PAST-FIRST (`[t-1, t-2, …]`), each paired with
    /// the [`crate::FrameTime`] it was drawn at, so a shell can diff them
    /// against the live frame exactly as it does the forward ghosts. The window
    /// CLIPS at the oldest recorded frame rather than extrapolating past it.
    /// The default is empty (no history) for producers without a model history.
    fn history_frames(
        &self,
        _divisions: usize,
        _dt: f32,
    ) -> Vec<(crate::Frame, crate::FrameTime)> {
        Vec::new()
    }

    /// The condition behind the latest `invariant` failure, and what the step
    /// recorded as scene frame `frame` changed.
    fn failure_details(&self, _frame: u64) -> crate::failure_caption::FailureDetails {
        Default::default()
    }

    /// Redraw exactly the recorded scene frames `picks`, newest first, as
    /// [`Self::history_frames`] does, each with its number. Frames that can't
    /// be redrawn are left out.
    fn recorded_frames(&self, _picks: &[u64]) -> Vec<(u64, crate::Frame, crate::FrameTime)> {
        Vec::new()
    }

    /// Seek the whole scene to a rendered frame for DISPLAY, WITHOUT branching
    /// (docs/time-travel.md T3, the draggable scrubber): restore model + world
    /// so the user can scrub back and forth freely while paused. The future is
    /// discarded only when play resumes from the scrubbed point (which commits
    /// a `rewind_scene_to` branch). The default is the honest refusal.
    fn seek_scene_to(&mut self, _rendered_frame: u64) -> Result<String, String> {
        Err("this producer does not support scene seek".to_string())
    }

    fn tick(&mut self, frame_time: crate::FrameTime);

    /// Whether this game defines the optional per-tick `sampledInput` hook.
    /// Shells use the capability check to avoid assembling snapshots for games
    /// that only consume edge events.
    fn samples_input(&self) -> bool {
        false
    }

    /// Whether the game defines any hook whose live shell input is available
    /// only while the pointer is captured (`mouseMove`, `mouseWheel`, or
    /// `mouseButton`). Shells use this capability to offer capture only when
    /// meaningful, and to teach when an explicit `mouseCapture: false` leaves
    /// a valid hook inert.
    fn uses_captured_mouse_input(&self) -> bool {
        false
    }

    /// Deliver held/device levels plus this fixed step's keyboard/mouse
    /// transitions immediately before one [`GameProducer::tick`]. The default
    /// drops it for replay/legacy producers; Functor Lang producers call
    /// `sampledInput(model, snapshot)`.
    fn sampled_input(&mut self, _snapshot: &crate::InputSnapshot) {}

    /// Deliver a keyboard event. `code` is a [`crate::Key`] as `i32`.
    fn key_event(&mut self, code: i32, is_down: bool);

    /// Deliver a mouse-move event in logical shell coordinates (window points
    /// on desktop, CSS pixels on web).
    fn mouse_move(&mut self, x: i32, y: i32);

    /// Deliver a mouse-wheel event (vertical scroll offset).
    fn mouse_wheel(&mut self, delta: i32);

    /// Deliver a mouse-button edge. `button` is a [`crate::MouseButton`] as
    /// `i32`. Defaulted (unlike the three above) so a replay producer, which
    /// has no game logic to run, stays untouched; the Functor Lang
    /// producers call `mouseButton(model, button, isDown)`.
    fn mouse_button(&mut self, _button: i32, _is_down: bool) {}

    /// Deliver an interaction on an interactive UI widget
    /// ([`crate::ui::UiEvent`], slot-addressed — docs/ui-interaction.md). The
    /// default drops it: the honest no-op for producers with no interactive
    /// UI (replays, producers whose games define no `ui`).
    fn ui_event(&mut self, _event: crate::ui::UiEvent) {}

    /// Draw the frame at `frame_time`. `alpha` is the presentation sub-step
    /// ([`crate::GameClock::alpha`]) handed to a three-parameter `draw`.
    fn render_at(&mut self, frame_time: crate::FrameTime, alpha: f32) -> crate::Frame;

    /// The clock the frame [`Self::render_at`] just drew renders at, which
    /// render-time animation (auto-playing clips, terrain time) samples: the
    /// shell's, except for a producer drawing another session's frames.
    fn render_time(&self, shell: crate::FrameTime) -> crate::FrameTime {
        shell
    }

    /// [`Self::render_at`] on a step boundary (`alpha` 0).
    fn render(&mut self, frame_time: crate::FrameTime) -> crate::Frame {
        self.render_at(frame_time, 0.0)
    }

    /// Record the shell-measured GL cost of the frame just presented — the wall
    /// time of the scene render pass (`render_ns`, interpreter → GL submission)
    /// and of the buffer swap (`swap_ns`, which captures vsync blocking). Unlike
    /// `tick`/`draw` (interpreter cost the producer times itself), these are
    /// measured in the imperative shell around the GL calls, so the shell folds
    /// them back here once per windowed frame after `swap_buffers`; the producer
    /// averages them into its rolling frame-stats window. The default drops them
    /// — the honest no-op for producers with no GL shell (replays, web). The
    /// headless desktop loop uses the same producer but never calls this (no
    /// GL), so its `render_us`/`swap_us` stay 0.
    fn record_gl_timing(&mut self, _render_ns: u64, _swap_ns: u64) {}

    /// Fold one frame's stage timing into telemetry: `sim_ns` is the time the
    /// producer spent running this frame's calls, `wait_ns` the time the
    /// render side blocked waiting on it (zero when they share a thread).
    fn record_stage_timing(&mut self, _sim_ns: u64, _wait_ns: u64) {}

    /// The game's declarative UI tree (`ui model`), lowered by the shell to a
    /// text overlay drawn on top of the frame.
    fn ui(&self) -> crate::ui::View;

    /// Whether each slot of [`GameProducer::ui`] takes its event, and of
    /// [`GameProducer::webview`]: one past the end does not, as every slot of a
    /// producer that drops them.
    fn open_ui_slots(&self) -> Vec<bool> {
        Vec::new()
    }
    fn open_webview_slots(&self) -> Vec<bool> {
        Vec::new()
    }

    /// The game's HTML/CSS webview tree (`webview model`), or `None` when the
    /// game defines no `webview`. The shell renders it above the frame: blitz
    /// composited as a GL texture natively, a real DOM overlay on wasm.
    /// Interactions come back through [`GameProducer::webview_event`].
    fn webview(&self) -> Option<crate::webview::HtmlNode> {
        None
    }

    /// Deliver an interaction on an interactive webview element (slot-addressed
    /// like [`GameProducer::ui_event`], against the webview's own handler
    /// table). The default drops it: the honest no-op for producers whose
    /// games define no `webview`.
    fn webview_event(&mut self, _event: crate::ui::UiEvent) {}

    /// The game's launch-time `config` value (fixed at load; the debug
    /// server's `GET /state` `config`). `None` when the game defines none.
    fn config(&self) -> Option<crate::runtime_settings::GameConfig> {
        None
    }

    /// The game's latest `settings(model)` value, which the shell applies when
    /// it changes (`GET /state` `settings`). `None` when the game defines no
    /// `settings` hook.
    fn settings(&self) -> Option<crate::runtime_settings::GameSettings> {
        None
    }

    /// A pretty-printed (Rust `Debug`) view of the live game model, for
    /// introspection (the debug server's `GET /state` `model` field). Opaque
    /// debug text — see the module doc; consumers must not parse it.
    fn state_debug(&self) -> String;

    /// A structured JSON view of the live game model (the debug server's
    /// `GET /state` `model` field, protocol v4) — the parseable sibling of
    /// [`GameProducer::state_debug`], via `functor_lang_prelude::value_to_json`:
    /// total and lossy (callables and host values become sigil-keyed
    /// placeholders). The default, `Null`, is the honest answer for producers
    /// without a structured model (e.g. the replay producer).
    fn state_json(&self) -> serde_json::Value {
        serde_json::Value::Null
    }

    /// How many times the live model has been REPLACED since the program
    /// loaded (the debug server's `GET /state` `model_revision`, protocol
    /// v10) — every entry point's return and every effect or network fold,
    /// counted at the producer's single model assignment.
    ///
    /// It exists because `frame` is not a version label for a NETWORKED
    /// model: pausing pins the clock, not the transport, so inbound messages
    /// keep folding through `update` while `frame` stands still. It counts
    /// replacements by GAME LOGIC only — a reload, a project load, and a
    /// timeline rewind replace the model without counting, because the driver
    /// performing one already knows it did. The default,
    /// `0`, is the honest answer for a producer whose model never changes
    /// under it (the replay producer replays recorded frames).
    fn model_revision(&self) -> u64 {
        0
    }

    /// The game's `pointingAt(model)` answer for the model shown now — a
    /// voice capsule's target, `/state.pointing_at` — cut to
    /// [`crate::functor_lang_producer::MAX_POINTING_AT`] bytes. Evaluated on
    /// each call, so shells call it on demand, never per frame. `None` when
    /// the game defines no hook, answers `None`, or the hook fails (a step
    /// error at the frame shown that fails no step).
    fn pointing_at(&mut self) -> Option<String> {
        None
    }

    /// The program's step errors (`/state.errors`, the shells' error card).
    /// `None` for producers that don't keep them.
    fn step_errors(&self) -> Option<&crate::step_errors::ErrorLog> {
        None
    }

    /// Whether anyone sees the shell's frames: a visible window, a capture
    /// run, or a client streaming a hidden one. A producer that fetches its
    /// frames from elsewhere (the mirror) fetches only while watched.
    fn set_watched(&mut self, _watched: bool) {}

    /// `/state.mirror`: `Some` only for a producer mirroring another session.
    fn mirror_state(&self) -> Option<crate::debug_protocol::MirrorState> {
        None
    }

    /// `/state.invariant`: the game's latest settled `invariant` failure.
    /// `None` for producers without the hook.
    fn invariant_violation(&self) -> Option<crate::debug_protocol::InvariantViolation> {
        None
    }

    /// Settled `invariant` failures since launch, never reset. A shell pauses
    /// its clock when this rises ([`crate::GameClock::pause_on_invariant`]).
    fn invariant_failures(&self) -> u64 {
        0
    }

    /// End a frame that rendered nothing: settle a pending `invariant` failure
    /// as `render_at` would, so the shell can read the count.
    fn settle_invariant(&mut self) {}

    /// The paused-inspector trace (visual-debugger PR2): the wire-contract JSON
    /// for the last real frame's entry-point invocations, replayed on demand
    /// while paused (the debug server's `GET /trace`). `paused` is the shell's
    /// clock state. The unpaused doc carries no `frame`/`tts` (it must stay
    /// byte-identical across idle polls — the LSP dedups on the doc bytes).
    /// The default is an inert doc — only the interpreter producer keeps a
    /// replay journal (a compiled/replay producer has no source to trace).
    fn inspector_trace(&mut self, _paused: bool) -> String {
        "{\"paused\":false,\"sources\":[],\"invocations\":[]}".to_string()
    }

    /// What `pointer` is on in the last frame drawn, and the code that drew it:
    /// `POST /pick` with a controller, a page's `__pick`. Runs `draw` again.
    fn pick_source(
        &mut self,
        _pointer: crate::source_pick::Pointer,
    ) -> Result<crate::debug_protocol::Pick, String> {
        Err("this producer has no .fun source to pick".to_string())
    }

    /// Name what [`crate::function_profile`] timed over `frames` frames.
    fn function_profile(
        &self,
        _frames: u32,
        _times: Vec<functor_lang::profile::CallTime>,
    ) -> Result<crate::function_profile::FunctionProfile, String> {
        Err("this producer has no .fun source to profile".to_string())
    }

    /// The shell delivered debug-injected input (`POST /input`) while the clock
    /// is PAUSED (visual-debugger PR2): no `tick` will run to sweep the
    /// journaled entry-point calls into the last-frame journal, so the producer
    /// folds them in now — the injection becomes a first-class invocation in
    /// `GET /trace` instead of a phantom on the resume frame's journal.
    /// Default: no-op (producers without a replay journal have nothing to fold).
    fn absorb_paused_input(&mut self) {}

    /// Take the networking commands the game queued this frame (a JSON array
    /// of [`crate::net::NetCommand`]). The shell performs the I/O and reports
    /// results back with `net_push_http_response` / `net_push_http_error`.
    fn net_drain_commands(&self) -> String;

    /// Deliver a completed HTTP response into the game's async inbox.
    fn net_push_http_response(&mut self, token: i32, status: i32, body: String);

    /// Deliver a transport-level failure for a request into the async inbox.
    fn net_push_http_error(&mut self, token: i32, message: String);

    /// Push the shell's current asset-loading snapshot
    /// ([`crate::asset::AssetCache::progress`]); a change fires the game's
    /// `Sub.assets` taggers with the frame's subscription messages. Default:
    /// no-op (a replay driver owns no asset cache, so it has nothing to
    /// report).
    fn push_asset_progress(&mut self, _progress: crate::asset::AssetProgress) {}

    /// Take the audio commands the game queued this frame (a JSON array of
    /// [`crate::audio::AudioCommand`]). The shell plays them on its device.
    fn audio_drain_commands(&self) -> String;

    /// The desired soundscape (`soundScape model`) as JSON
    /// ([`crate::audio::AudioScene`]), reconciled by the shell against its
    /// live voices.
    fn audio_scene_json(&self) -> String;

    /// Take the persistent-connection commands (connect/send/close) queued
    /// this frame, as a JSON array of [`crate::net::ConnCommand`].
    fn net_drain_conn_commands(&self) -> String;

    /// Deliver a connection event into the game's inbound queue, tagged with
    /// the connection's key (its endpoint url).
    fn net_push_connected(&mut self, key: String, conn: i32);
    fn net_push_conn_message(&mut self, key: String, conn: i32, text: String);
    fn net_push_disconnected(&mut self, key: String, conn: i32);
    fn net_push_conn_error(&mut self, key: String, conn: i32, message: String);

    /// Deliver a `Sub.microphone` event for the sub keyed `key` (its url).
    /// Default: dropped (a producer with no subscriptions to route to).
    fn mic_push_event(&mut self, _key: String, _event: crate::microphone::MicEvent) {}

    /// Report that a `playThen` one-shot (`token`) finished, so the game
    /// delivers its completion message.
    fn audio_push_finished(&mut self, token: i32);

    /// Take the `Effect.preload` commands the game queued this frame (a JSON
    /// array of [`crate::asset::preload::PreloadCommand`]). The shell warms
    /// its asset cache with them and POLLS each load to settlement (see
    /// `SceneContext::drive_preloads`); a driver without an asset cache just
    /// ignores the returned JSON. The default DRAINS the process-global
    /// queue — never leaves it accumulating — so implementors are correct by
    /// default (the queue lives in this crate, unlike the per-producer state
    /// behind the other methods).
    fn preload_drain_commands(&self) -> String {
        crate::asset::preload::drain_commands_json()
    }

    /// Report that a preload (`token`) SETTLED — loaded or failed — so the
    /// game delivers its `preloadThen` completion message. `u64` end to end —
    /// a new surface takes no i32 narrowing (unlike the legacy audio token).
    /// Default: no-op.
    fn preload_push_settled(&mut self, _token: u64) {}

    fn quit(&mut self);
}

/// Told how a load off the frame thread ended ([`GameProducer::when_loaded`]).
pub type LoadWaiter = Box<dyn FnOnce(Result<String, String>) + Send>;

/// `POST /load-project` under the same-file entry role that push DECLARED —
/// a NEW game, so it may name any role.
///
/// `role` is `None` when the push declared none (an older CLI, `functor push`,
/// the MCP tools): the role already in force stands. A rejected push restores
/// the previous role, so the live program and the role that produced it stay
/// in agreement — the next role-less push still runs the role in force rather
/// than a role the runtime never managed to load.
pub fn load_with_role(
    game: &mut dyn GameProducer,
    role: Option<crate::functor_lang_producer::EntryRole>,
    load: impl FnOnce(&mut dyn GameProducer) -> Result<String, String>,
) -> Result<String, String> {
    with_role(game, role, load)
}

/// Answer a reload request with `result`: now, or, when the reload runs off
/// the frame thread, once it lands.
pub fn answer_reload(
    game: &mut dyn GameProducer,
    result: Result<String, String>,
    response: std::sync::mpsc::Sender<Result<String, String>>,
) {
    if result.is_ok() && game.load_pending() {
        game.when_loaded(Box::new(move |status| {
            let _ = response.send(status);
        }));
    } else {
        let _ = response.send(result);
    }
}

/// `POST /reload-project` under the declared role — the model-PRESERVING
/// push, so it may only re-declare the role already running.
///
/// Adopting a different role here would hand the old role's model to the new
/// role's `tick`, which is a different game wearing the previous one's state.
/// That is a `/load-project`, and the error says so.
pub fn reload_with_role(
    game: &mut dyn GameProducer,
    role: Option<crate::functor_lang_producer::EntryRole>,
    reload: impl FnOnce(&mut dyn GameProducer) -> Result<String, String>,
) -> Result<String, String> {
    if let Some(role) = &role {
        if let Some(current) = game.entry_role() {
            if &current != role {
                return Err(format!(
                    "this push declares {}, but the running program is {} — a role change \
starts a different game, so push it to /load-project (its model comes from that role's `init`)",
                    describe_role(role),
                    describe_role(&current)
                ));
            }
        }
    }
    with_role(game, role, reload)
}

fn describe_role(role: &crate::functor_lang_producer::EntryRole) -> String {
    use crate::functor_lang_producer::EntryRole;
    match role {
        EntryRole::Module(name) => format!("entry module `{name}`"),
        EntryRole::Prefix(prefix) if prefix.is_empty() => "the unprefixed contract".to_string(),
        EntryRole::Prefix(prefix) => format!("entry prefix `{prefix}`"),
    }
}

fn with_role(
    game: &mut dyn GameProducer,
    role: Option<crate::functor_lang_producer::EntryRole>,
    load: impl FnOnce(&mut dyn GameProducer) -> Result<String, String>,
) -> Result<String, String> {
    let previous = match role {
        None => None,
        Some(role) => match game.set_entry_role(role) {
            Some(previous) => Some(previous),
            // A producer with no role concept cannot honor the declaration.
            // Refusing beats loading SOMETHING under the wrong contract.
            None => {
                return Err(
                    "this producer cannot boot a same-file entry role (not an .fun game)"
                        .to_string(),
                )
            }
        },
    };
    let result = load(game);
    if result.is_err() {
        if let Some(previous) = previous {
            game.set_entry_role(previous);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use crate::audio::{AudioCommand, AudioScene, AudioSource};
    use crate::net::{ConnCommand, HttpMethod, NetCommand, NetInbound};
    use crate::ui::{Anchor, View};
    use crate::{Camera, Frame, FrameTime, Key, Light, Scene3D, SceneObject};

    /// Pin a value's exact wire form: it must serialize to `expected` and
    /// decode back from it. This is what makes a serde rename / retagging /
    /// field change fail a test (round-trip-only checks are self-consistent
    /// and would stay green).
    fn assert_wire<T>(value: &T, expected: &str)
    where
        T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
    {
        assert_eq!(serde_json::to_string(value).expect("serialize"), expected);
        let back: T = serde_json::from_str(expected).expect("deserialize");
        assert_eq!(*value, back);
    }

    /// Round-trip a value through JSON and assert the serialized form is
    /// stable (serialize → deserialize → serialize gives the same string).
    /// For types that don't derive `PartialEq` and are too large to pin as a
    /// literal (`Frame`); shape pinning for those relies on the hard-coded
    /// legacy-decode literals below.
    fn assert_json_stable<T: serde::Serialize + serde::de::DeserializeOwned>(value: &T) {
        let json = serde_json::to_string(value).expect("serialize");
        let back: T = serde_json::from_str(&json).expect("deserialize");
        let json2 = serde_json::to_string(&back).expect("re-serialize");
        assert_eq!(json, json2);
    }

    #[test]
    fn sprite_atlas_material_wire_is_pinned() {
        use crate::{MaterialDescription, SpriteSampling, TextureDescription};

        let material = MaterialDescription::sprite_texture_tinted(
            TextureDescription::FileClamped("hero-atlas.png".to_string()),
            Some([96.0, 0.0, 96.0, 96.0]),
            SpriteSampling::Nearest,
            1.0,
            1.0,
            1.0,
            0.5,
        );
        let json = serde_json::to_string(&material).expect("serialize sprite material");
        assert_eq!(
            json,
            r#"{"SpriteTexture":{"color":[1.0,1.0,1.0,0.5],"texture":{"FileClamped":"hero-atlas.png"},"source_pixels":[96.0,0.0,96.0,96.0],"sampling":"Nearest"}}"#
        );
        let back: MaterialDescription =
            serde_json::from_str(&json).expect("deserialize sprite material");
        assert_eq!(serde_json::to_string(&back).unwrap(), json);
    }

    /// The filled-2D-shape geometry carries its points inline, so its wire shape
    /// is pinned like the sprite atlas material above — a silent change here
    /// would break any consumer reading `GET /scene`.
    #[test]
    fn convex_polygon_geometry_wire_is_pinned() {
        use crate::{Scene3D, SceneObject, Shape};

        let scene = Scene3D {
            obj: SceneObject::Geometry(Shape::ConvexPolygon {
                points: vec![[0.0, 0.0], [2.0, 0.0], [1.0, 1.5]],
            }),
            xform: cgmath::Matrix4::from_scale(1.0),
        };
        let json = serde_json::to_string(&scene.obj).expect("serialize polygon geometry");
        assert_eq!(
            json,
            r#"{"Geometry":{"ConvexPolygon":{"points":[[0.0,0.0],[2.0,0.0],[1.0,1.5]]}}}"#
        );
        let back: SceneObject = serde_json::from_str(&json).expect("deserialize polygon geometry");
        assert_eq!(serde_json::to_string(&back).unwrap(), json);
    }

    /// The triangle-mesh geometry carries its data inline (the `Arc` is
    /// transparent on the wire), pinned like the polygon above.
    #[test]
    fn mesh_geometry_wire_is_pinned() {
        use crate::scene3d::MeshData;
        use crate::{SceneObject, Shape};

        let obj = SceneObject::Geometry(Shape::Mesh {
            mesh: std::sync::Arc::new(MeshData {
                positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                triangles: vec![[0, 1, 2]],
            }),
        });
        let json = serde_json::to_string(&obj).expect("serialize mesh geometry");
        assert_eq!(
            json,
            r#"{"Geometry":{"Mesh":{"mesh":{"positions":[[0.0,0.0,0.0],[1.0,0.0,0.0],[0.0,1.0,0.0]],"triangles":[[0,1,2]]}}}}"#
        );
        let back: SceneObject = serde_json::from_str(&json).expect("deserialize mesh geometry");
        assert_eq!(back, obj);
    }

    /// The billboard geometry is a bare unit variant on the wire — pinned so
    /// `GET /scene` consumers and `Scene.equals` see a stable tag (the
    /// view-dependence is draw-time only and never serializes).
    #[test]
    fn billboard_geometry_wire_is_pinned() {
        use crate::{SceneObject, Shape};

        let obj = SceneObject::Geometry(Shape::Billboard);
        let json = serde_json::to_string(&obj).expect("serialize billboard geometry");
        assert_eq!(json, r#"{"Geometry":"Billboard"}"#);
        let back: SceneObject = serde_json::from_str(&json).expect("deserialize billboard geometry");
        assert_eq!(serde_json::to_string(&back).unwrap(), json);
    }

    /// The translucent-subtree node carries its alpha inline, so its wire shape
    /// is pinned like the variants above — `GET /scene`, `Scene.equals` and the
    /// extrapolation copies all read it.
    #[test]
    fn opacity_subtree_wire_is_pinned() {
        use crate::{Scene3D, SceneObject, Shape};

        let scene = SceneObject::Opacity(
            0.35,
            vec![Scene3D {
                obj: SceneObject::Geometry(Shape::Cube),
                xform: cgmath::Matrix4::from_scale(1.0),
            }],
        );
        let json = serde_json::to_string(&scene).expect("serialize opacity subtree");
        assert_eq!(
            json,
            r#"{"Opacity":[0.35,[{"obj":{"Geometry":"Cube"},"xform":[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]]}]]}"#
        );
        let back: SceneObject = serde_json::from_str(&json).expect("deserialize opacity subtree");
        assert_eq!(serde_json::to_string(&back).unwrap(), json);
    }

    /// `Scene.castShadows` is a flag and its children.
    #[test]
    fn cast_shadows_wire_is_pinned() {
        use crate::{Scene3D, SceneObject};

        let scene = SceneObject::CastShadows(false, vec![Scene3D::cube()]);
        let json = serde_json::to_string(&scene).expect("serialize");
        assert_eq!(
            json,
            r#"{"CastShadows":[false,[{"obj":{"Geometry":"Cube"},"xform":[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]]}]]}"#
        );
        let back: SceneObject = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, scene);
    }

    /// `Scene.daylight` is an amount and its children.
    #[test]
    fn daylight_wire_is_pinned() {
        use crate::{Scene3D, SceneObject};

        let scene = SceneObject::Daylight(0.5, vec![Scene3D::cube()]);
        let json = serde_json::to_string(&scene).expect("serialize");
        assert_eq!(
            json,
            r#"{"Daylight":[0.5,[{"obj":{"Geometry":"Cube"},"xform":[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]]}]]}"#
        );
        let back: SceneObject = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, scene);
    }

    /// `Scene.facing` is its children.
    #[test]
    fn facing_wire_is_pinned() {
        use crate::{Scene3D, SceneObject};

        let scene = SceneObject::Facing(vec![Scene3D::cube()]);
        let json = serde_json::to_string(&scene).expect("serialize");
        assert_eq!(
            json,
            r#"{"Facing":[{"obj":{"Geometry":"Cube"},"xform":[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]]}]}"#
        );
        let back: SceneObject = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, scene);
    }

    /// `Scene.keepResident` is its children.
    #[test]
    fn resident_wire_is_pinned() {
        use crate::{Scene3D, SceneObject};

        let scene = SceneObject::Resident(vec![Scene3D::cube()]);
        let json = serde_json::to_string(&scene).expect("serialize");
        assert_eq!(
            json,
            r#"{"Resident":[{"obj":{"Geometry":"Cube"},"xform":[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]]}]}"#
        );
        let back: SceneObject = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, scene);
    }

    /// Portal-culling nodes carry their cells and ids inline; decoding
    /// validates the cells again.
    #[test]
    fn cells_wire_is_pinned() {
        use crate::cells::{Cell, Cells, CellsData, Plane};
        use crate::{CellsNode, Scene3D, SceneObject};

        let axis = |i: usize, sign: f32, d: f32| {
            let mut n = [0.0; 3];
            n[i] = sign;
            Plane { n, d }
        };
        let cell = Cell {
            planes: (0..3)
                .flat_map(|i| [axis(i, 1.0, 0.0), axis(i, -1.0, 1.0)])
                .collect(),
        };
        let cells = Cells::new(CellsData {
            cells: vec![cell],
            portals: vec![],
            ..Default::default()
        })
        .unwrap();
        let marked = Scene3D {
            obj: SceneObject::Cells(CellsNode::In(vec![0]), vec![]),
            xform: cgmath::Matrix4::from_scale(1.0),
        };
        let scene = SceneObject::Cells(CellsNode::Walk(std::sync::Arc::new(cells)), vec![marked]);
        let json = serde_json::to_string(&scene).expect("serialize cells");
        assert_eq!(
            json,
            r#"{"Cells":[{"Walk":{"cells":[{"planes":[{"n":[1.0,0.0,0.0],"d":0.0},{"n":[-1.0,0.0,0.0],"d":1.0},{"n":[0.0,1.0,0.0],"d":0.0},{"n":[0.0,-1.0,0.0],"d":1.0},{"n":[0.0,0.0,1.0],"d":0.0},{"n":[0.0,0.0,-1.0],"d":1.0}]}],"portals":[]}},[{"obj":{"Cells":[{"In":[0]},[]]},"xform":[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]]}]]}"#
        );
        let back: SceneObject = serde_json::from_str(&json).expect("deserialize cells");
        assert_eq!(back, scene);
        let open = json.replace(r#"{"n":[0.0,0.0,-1.0],"d":1.0}"#, "");
        assert!(serde_json::from_str::<SceneObject>(&open.replace(",]", "]")).is_err());
    }

    /// The instanced node's template + compact channel records are visible to
    /// `GET /scene` and must remain decodable by consumers advertising
    /// protocol v13.
    #[test]
    fn instanced_wire_is_pinned() {
        use crate::{InstanceData, MaterialDescription, Scene3D, SceneObject};

        let template = Scene3D {
            obj: SceneObject::Material(
                MaterialDescription::lit(1.0, 0.5, 0.25, 1.0),
                vec![Scene3D::cube()],
            ),
            xform: cgmath::Matrix4::from_scale(1.0),
        };
        let scene = Scene3D::instanced(
            template,
            vec![InstanceData {
                position: [1.0, 2.0, 3.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [0.5, 1.0, 2.0],
                tint: [0.2, 0.4, 0.8],
            }],
        );
        let json = serde_json::to_string(&scene.obj).expect("serialize instanced node");
        assert_eq!(
            json,
            r#"{"Instanced":{"template":{"obj":{"Material":[{"Lit":{"color":[1.0,0.5,0.25,1.0],"texture":null,"normal_map":null}},[{"obj":{"Geometry":"Cube"},"xform":[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]]}]]},"xform":[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]]},"instances":[{"position":[1.0,2.0,3.0],"rotation":[0.0,0.0,0.0,1.0],"scale":[0.5,1.0,2.0],"tint":[0.2,0.4,0.8]}]}}"#
        );
        let back: SceneObject = serde_json::from_str(&json).expect("deserialize instanced node");
        assert_eq!(back, scene.obj);

        // Paints add one field; the instances keep their shape.
        let SceneObject::Instanced {
            template,
            instances,
            ..
        } = scene.obj
        else {
            unreachable!()
        };
        let painted = Scene3D::instanced_painted(
            *template,
            instances,
            vec![crate::scene3d::PaintData {
                tint: [1.0, 0.5, 1.0],
                glow: 0.25,
            }],
        );
        let json = serde_json::to_string(&painted.obj).expect("serialize painted node");
        assert!(json.ends_with(
            r#""tint":[0.2,0.4,0.8]}],"paints":[{"tint":[1.0,0.5,1.0],"glow":0.25}]}}"#
        ));
        let back: SceneObject = serde_json::from_str(&json).expect("deserialize painted node");
        assert_eq!(back, painted.obj);
    }

    #[test]
    fn two_bone_reach_animation_wire_is_pinned() {
        use crate::anim::AnimExpr;

        let reach = AnimExpr::Reach {
            root: "upper".to_string(),
            middle: "lower".to_string(),
            end: "hand".to_string(),
            target: [1.0, 2.0, 3.0],
            weight: 0.75,
            expr: Box::new(AnimExpr::Rest),
        };
        let json = serde_json::to_string(&reach).expect("serialize two-bone reach");
        assert_eq!(
            json,
            r#"{"Reach":{"root":"upper","middle":"lower","end":"hand","target":[1.0,2.0,3.0],"weight":0.75,"expr":"Rest"}}"#
        );
        let back: AnimExpr = serde_json::from_str(&json).expect("deserialize two-bone reach");
        assert_eq!(serde_json::to_string(&back).unwrap(), json);
    }

    #[test]
    fn joint_orient_animation_wire_is_pinned() {
        use crate::anim::AnimExpr;

        let orient = AnimExpr::Orient {
            joint: "hand".to_string(),
            rotation: [0.0, 0.5, 0.0, 0.5],
            weight: 0.75,
            expr: Box::new(AnimExpr::Rest),
        };
        let json = serde_json::to_string(&orient).expect("serialize orient");
        assert_eq!(
            json,
            r#"{"Orient":{"joint":"hand","rotation":[0.0,0.5,0.0,0.5],"weight":0.75,"expr":"Rest"}}"#
        );
        let back: AnimExpr = serde_json::from_str(&json).expect("deserialize orient");
        assert_eq!(back, orient);
    }

    #[test]
    fn joint_place_animation_wire_is_pinned() {
        use crate::anim::{AnimExpr, Placement};

        let place = AnimExpr::Place {
            joints: vec![Placement {
                joint: "wrist".to_string(),
                position: [0.0, 1.5, -0.25],
                rotation: [0.0, 0.5, 0.0, 0.5],
            }],
            expr: Box::new(AnimExpr::Rest),
        };
        let json = serde_json::to_string(&place).expect("serialize place");
        assert_eq!(
            json,
            r#"{"Place":{"joints":[{"joint":"wrist","position":[0.0,1.5,-0.25],"rotation":[0.0,0.5,0.0,0.5]}],"expr":"Rest"}}"#
        );
        let back: AnimExpr = serde_json::from_str(&json).expect("deserialize place");
        assert_eq!(back, place);
    }

    // A representative draw3d output: every Shape variant, every SceneObject
    // variant, transformed geometry, a material wrapper, all four light
    // kinds, and a render-target pass with a scene that samples it.
    #[test]
    fn frame_round_trips() {
        use crate::math::Angle;
        use crate::render_target::RenderTargetDescriptor;
        use crate::{
            MaterialDescription, ModelDescription, ModelHandle, RenderTargetPass, Shape,
            TextureDescription,
        };
        use cgmath::{Matrix4, SquareMatrix};

        let scene = Scene3D {
            obj: SceneObject::Group(vec![
                Scene3D {
                    obj: SceneObject::Material(
                        MaterialDescription::color(1.0, 0.5, 0.25, 1.0),
                        vec![Scene3D::cube()
                            .rotate_y(Angle::from_degrees(45.0))
                            .translate_x(2.0)],
                    ),
                    xform: Matrix4::identity(),
                },
                Scene3D::sphere().scale_y(2.0),
                Scene3D::cylinder(),
                Scene3D::quad(),
                Scene3D::plane(),
                Scene3D {
                    obj: SceneObject::Geometry(Shape::Heightmap {
                        rows: 2,
                        cols: 2,
                        heights: vec![0.0, 0.5, 1.0, 0.25],
                    }),
                    xform: Matrix4::identity(),
                },
                Scene3D::model(ModelDescription {
                    handle: ModelHandle::File("barrel.glb".to_string()),
                    overrides: vec![],
                    animation: None,
                    while_pending: vec![],
                    parts: Vec::new(),
                }),
                Scene3D::instanced(
                    Scene3D {
                        obj: SceneObject::Material(
                            MaterialDescription::lit(0.9, 0.4, 0.2, 1.0),
                            vec![Scene3D::cube()],
                        ),
                        xform: Matrix4::identity(),
                    },
                    vec![crate::InstanceData {
                        position: [1.0, 2.0, 3.0],
                        rotation: [0.0, 0.7071, 0.0, 0.7071],
                        scale: [0.5, 1.0, 2.0],
                        tint: [0.2, 0.4, 0.8],
                    }],
                ),
                // A monitor: samples the "feed" render target declared below.
                Scene3D {
                    obj: SceneObject::Material(
                        MaterialDescription::emissive_texture(TextureDescription::RenderTarget(
                            "feed".to_string(),
                        )),
                        vec![Scene3D::quad()],
                    ),
                    xform: Matrix4::identity(),
                },
            ]),
            xform: Matrix4::identity(),
        };
        let frame = Frame {
            camera: Camera::default(),
            scene,
            lights: vec![
                Light::ambient(0.1, 0.1, 0.1),
                Light::directional(-1.0, -1.0, 0.0, 1.0, 1.0, 1.0, 0.8).cast_shadows(),
                Light::point(0.0, 2.0, 0.0, 1.0, 0.0, 0.0, 1.0, 10.0),
                Light::spot(0.0, 3.0, 0.0, 0.0, -1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 15.0, 0.5),
            ],
            render_targets: vec![RenderTargetPass {
                target: RenderTargetDescriptor::new("feed"),
                frame: Frame::new(Camera::default(), Scene3D::cube()),
            }],
            ui_targets: vec![crate::UiTargetPass {
                target: RenderTargetDescriptor::new("hud"),
                view: crate::ui::View::Column(vec![crate::ui::View::Text {
                    text: "score 3".to_string(),
                    color: [255, 255, 255],
                    font: None,
                }]),
            }],
            web_pages: vec![],
            portals: vec![],
            portals_from: None,
            fog: Some(crate::fog::Fog::linear(4.0, 30.0, 0.5, 0.6, 0.7)),
            skybox: Some(crate::skybox::SkyboxDescription::new(
                "px.jpg", "nx.jpg", "py.jpg", "ny.jpg", "pz.jpg", "nz.jpg",
            )),
            clear_color: Some([0.2, 0.4, 0.6]),
            sky_zenith: Some([0.3, 0.5, 0.9]),
            sprite_layers: vec![],
            pure_2d: false,
            passthrough: true,
            stand_in_room: Some(Box::new(Scene3D::cube())),
            surface_grid: Some(crate::surface_grid::SurfaceGrid {
                cell: 0.25,
                color: [0.35, 0.9, 1.0],
            }),
            fused_room: Some(crate::surface_grid::SurfaceGrid {
                cell: 0.5,
                color: [1.0, 0.5, 0.0],
            }),
            room_occlusion: true,
            close_up: Some(Box::new(crate::close_up::CloseUp { near: 0.25, scene: Scene3D::cube() })),
        };
        assert_json_stable(&frame);
        assert!(serde_json::to_string(&frame)
            .unwrap()
            .contains(r#""close_up":{"near":0.25,"scene":{"obj":{"Geometry":"Cube"}"#));
        assert!(serde_json::to_string(&frame)
            .unwrap()
            .contains(r#""stand_in_room":{"obj":{"Geometry":"Cube"}"#));
        assert!(serde_json::to_string(&frame)
            .unwrap()
            .contains(r#""surface_grid":{"cell":0.25,"color":[0.35,0.9,1.0]}"#));
        assert!(serde_json::to_string(&frame)
            .unwrap()
            .contains(r#""fused_room":{"cell":0.5,"color":[1.0,0.5,0.0]}"#));
        assert!(serde_json::to_string(&frame)
            .unwrap()
            .contains(r#""sky_zenith":[0.3,0.5,0.9]"#));

        // `lights` was added to Frame later (`render_targets` and `fog` later
        // still); a frame serialized without them must still decode
        // (serde(default)) — old producers stay readable. This literal also
        // pins the minimal Frame wire shape.
        let legacy: Frame =
            serde_json::from_str(r#"{"camera":{"eye":[0.0,0.0,-5.0],"target":[0.0,0.0,0.0],"up":[0.0,1.0,0.0],"fov_radians":0.785,"near":0.1,"far":100.0},"scene":{"obj":{"Geometry":"Cube"},"xform":[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0],[0.0,0.0,0.0,1.0]]}}"#)
                .expect("frame without lights decodes");
        assert!(legacy.lights.is_empty());
        assert!(legacy.render_targets.is_empty());
        assert!(legacy.ui_targets.is_empty());
        assert!(legacy.fog.is_none());
        assert!(legacy.skybox.is_none());
        assert!(legacy.clear_color.is_none());
        assert!(legacy.sprite_layers.is_empty());
        assert!(legacy.stand_in_room.is_none());
        assert!(legacy.surface_grid.is_none());
        assert!(legacy.fused_room.is_none());
    }

    // The render-target wire vocabulary: the reader (a texture by target id)
    // and the writer's descriptor (id + size). Both sides key on the id string.
    #[test]
    fn render_target_wire_is_pinned() {
        use crate::render_target::RenderTargetDescriptor;
        use crate::TextureDescription;

        assert_wire(
            &TextureDescription::RenderTarget("feed".to_string()),
            r#"{"RenderTarget":"feed"}"#,
        );
        assert_wire(
            &RenderTargetDescriptor::new("feed"),
            r#"{"id":"feed","width":512,"height":512}"#,
        );
        // A ui-target pass: the same descriptor plus the View painted into it
        // (`Frame.withUiTarget`).
        assert_wire(
            &crate::UiTargetPass {
                target: RenderTargetDescriptor::new("hud"),
                view: crate::ui::View::Text {
                    text: "score 3".to_string(),
                    color: [255, 255, 255],
                    font: None,
                },
            },
            r#"{"target":{"id":"hud","width":512,"height":512},"view":{"Text":{"text":"score 3","color":[255,255,255],"font":null}}}"#,
        );
    }

    // A pixel texture (v20) carries its RGBA8 pixels inline; reading it back
    // validates and builds a new texture (identity is not on the wire).
    #[test]
    fn pixel_texture_wire_is_pinned() {
        use crate::texture::{ColorSpace, PixelData, PixelEncoding};
        use crate::TextureDescription;

        let pixels = PixelData::new(1, 1, PixelEncoding::Rgba8, ColorSpace::Srgb, &[1, 2, 3, 4]);
        let texture = TextureDescription::Data(std::sync::Arc::new(pixels.unwrap()));
        let json = serde_json::to_string(&texture).unwrap();
        assert_eq!(
            json,
            r#"{"Data":{"width":1,"height":1,"colorSpace":"Srgb","rgba8":[1,2,3,4]}}"#
        );
        let back: TextureDescription = serde_json::from_str(&json).unwrap();
        assert_eq!(serde_json::to_string(&back).unwrap(), json);
    }

    // A layered atlas carries its layers inline; `Texture.withLayers`
    // adds the intensities.
    #[test]
    fn layered_texture_wire_is_pinned() {
        use crate::texture::{ColorSpace, Layer, LayeredImage, PixelData, PixelEncoding};
        use crate::TextureDescription;

        let pixels = PixelData::new(1, 1, PixelEncoding::Rgba8, ColorSpace::Linear, &[1, 2, 3, 4]);
        let layer = Layer { id: 7.0, rgba8: vec![5, 6, 7, 8] };
        let image = LayeredImage { x: 0, y: 0, width: 1, height: 1, padding: 0, layers: vec![layer] };
        let texture = TextureDescription::Layered {
            base: std::sync::Arc::new(pixels.unwrap().with_layers(vec![image]).unwrap()),
            intensities: vec![(7.0, 0.5)],
        };
        let json = serde_json::to_string(&texture).unwrap();
        assert_eq!(
            json,
            r#"{"Layered":{"base":{"width":1,"height":1,"colorSpace":"Linear","rgba8":[1,2,3,4],"layers":[{"x":0,"y":0,"width":1,"height":1,"padding":0,"layers":[{"id":7.0,"rgba8":[5,6,7,8]}]}]},"intensities":[[7.0,0.5]]}}"#
        );
        let back: TextureDescription = serde_json::from_str(&json).unwrap();
        assert_eq!(serde_json::to_string(&back).unwrap(), json);
        let outside = json.replace(r#""x":0"#, r#""x":1"#);
        assert!(serde_json::from_str::<TextureDescription>(&outside).is_err());
    }

    // The `Asset.whilePending` wire vocabulary (protocol v2): the model
    // chain field is OMITTED when empty (chainless frames keep the v1
    // shape), and chained textures use the FileWhilePending variant.
    #[test]
    fn while_pending_wire_is_pinned() {
        use crate::scene3d::{ModelDescription, ModelHandle};
        use crate::TextureDescription;

        // ModelDescription has no PartialEq (matrix overrides), so pin the
        // JSON text and round-trip by re-serialization instead.
        let pin_model = |model: &ModelDescription, expected: &str| {
            let json = serde_json::to_string(model).expect("serialize");
            assert_eq!(json, expected);
            let back: ModelDescription = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(serde_json::to_string(&back).unwrap(), json);
        };
        let chainless = ModelDescription {
            handle: ModelHandle::File("boss.glb".to_string()),
            overrides: vec![],
            animation: None,
            while_pending: vec![],
            parts: Vec::new(),
        };
        pin_model(
            &chainless,
            r#"{"handle":{"File":"boss.glb"},"overrides":[],"animation":null}"#,
        );
        let chained = ModelDescription {
            while_pending: vec!["low.glb".to_string(), "cube.glb".to_string()],
            ..chainless
        };
        pin_model(
            &chained,
            r#"{"handle":{"File":"boss.glb"},"overrides":[],"animation":null,"while_pending":["low.glb","cube.glb"]}"#,
        );
        let selected = ModelDescription {
            parts: vec![vec!["Body".to_string()]],
            ..chained
        };
        pin_model(
            &selected,
            r#"{"handle":{"File":"boss.glb"},"overrides":[],"animation":null,"while_pending":["low.glb","cube.glb"],"parts":[["Body"]]}"#,
        );

        assert_wire(
            &TextureDescription::File("wood.png".to_string()),
            r#"{"File":"wood.png"}"#,
        );
        assert_wire(
            &TextureDescription::FileWhilePending {
                file: "wood.png".to_string(),
                while_pending: vec!["grey.png".to_string()],
            },
            r#"{"FileWhilePending":{"file":"wood.png","while_pending":["grey.png"]}}"#,
        );
    }

    // The skybox wire vocabulary: six face paths in GL upload order.
    #[test]
    fn skybox_wire_is_pinned() {
        use crate::skybox::SkyboxDescription;

        assert_wire(
            &SkyboxDescription::new("px.jpg", "nx.jpg", "py.jpg", "ny.jpg", "pz.jpg", "nz.jpg"),
            r#"{"px":"px.jpg","nx":"nx.jpg","py":"py.jpg","ny":"ny.jpg","pz":"pz.jpg","nz":"nz.jpg"}"#,
        );
    }

    // The fog wire vocabulary: both models, color as a plain [r,g,b].
    #[test]
    fn fog_wire_is_pinned() {
        use crate::fog::Fog;

        assert_wire(
            &Fog::linear(4.0, 30.0, 0.5, 0.6, 0.7),
            r#"{"Linear":{"near":4.0,"far":30.0,"color":[0.5,0.6,0.7]}}"#,
        );
        assert_wire(
            &Fog::exp(0.08, 0.5, 0.6, 0.7),
            r#"{"Exp":{"density":0.08,"color":[0.5,0.6,0.7]}}"#,
        );
        assert_wire(
            &Fog::height(0.02, 0.05, 1.0, 100.0, 400.0, 0.5, 0.6, 0.7),
            r#"{"Height":{"density":0.02,"falloff":0.05,"base_y":1.0,"near":100.0,"far":400.0,"color":[0.5,0.6,0.7]}}"#,
        );
    }

    #[test]
    fn frame_time_round_trips() {
        let time = FrameTime {
            tts: 12.5,
            dts: 0.016,
        };
        let json = serde_json::to_string(&time).unwrap();
        let back: FrameTime = serde_json::from_str(&json).unwrap();
        assert_eq!(time.tts, back.tts);
        assert_eq!(time.dts, back.dts);
    }

    // The wire representation of a key is its i32 discriminant (key_event /
    // Input.ofKeyCode), NOT its serde name — anchor the discriminant table so
    // inserting a variant mid-enum (which renumbers everything after it) fails
    // here instead of silently breaking every F# game's input.
    #[test]
    fn key_discriminants_are_pinned() {
        assert_eq!(Key::Unknown as i32, 0);
        assert_eq!(Key::A as i32, 1);
        assert_eq!(Key::Z as i32, 26);
        assert_eq!(Key::Up as i32, 27);
        assert_eq!(Key::Down as i32, 28);
        assert_eq!(Key::Left as i32, 29);
        assert_eq!(Key::Right as i32, 30);
        assert_eq!(Key::Space as i32, 31);
        assert_eq!(Key::Enter as i32, 32);
        assert_eq!(Key::Escape as i32, 33);
        assert_eq!(Key::Num9 as i32, 43);
        assert_eq!(Key::Tab as i32, 44);
        assert_eq!(Key::F1 as i32, 48);
        assert_eq!(Key::Slash as i32, 69);
        // Serde uses the names (the debug server's held_keys), pinned too.
        assert_wire(&Key::W, r#""W""#);
        assert_wire(&Key::Escape, r#""Escape""#);
    }

    /// Same contract as the keys above: a mouse button crosses the boundary as
    /// its i32 discriminant, so the table is pinned here.
    #[test]
    fn mouse_button_discriminants_are_pinned() {
        use crate::MouseButton;
        assert_eq!(MouseButton::Unknown as i32, 0);
        assert_eq!(MouseButton::Left as i32, 1);
        assert_eq!(MouseButton::Right as i32, 2);
        assert_eq!(MouseButton::Middle as i32, 3);
        assert_wire(&MouseButton::Left, r#""Left""#);
    }

    #[test]
    fn net_commands_are_pinned() {
        assert_wire(
            &NetCommand::HttpRequest {
                token: 7,
                method: HttpMethod::Post,
                url: "https://example.com/state".to_string(),
                headers: vec![("content-type".to_string(), "application/json".to_string())],
                body: b"{}".to_vec(),
            },
            r#"{"HttpRequest":{"token":7,"method":"Post","url":"https://example.com/state","headers":[["content-type","application/json"]],"body":[123,125]}}"#,
        );
        // All five ConnCommand variants; Send also pins ConnectionId (u64) and
        // the bytes-as-number-array payload encoding.
        assert_wire(
            &ConnCommand::Connect {
                key: "ws://server".to_string(),
                url: "ws://server".to_string(),
            },
            r#"{"Connect":{"key":"ws://server","url":"ws://server"}}"#,
        );
        assert_wire(
            &ConnCommand::Listen {
                key: "0.0.0.0:9001".to_string(),
                addr: "0.0.0.0:9001".to_string(),
            },
            r#"{"Listen":{"key":"0.0.0.0:9001","addr":"0.0.0.0:9001"}}"#,
        );
        assert_wire(
            &ConnCommand::Send {
                conn: 3,
                payload: vec![1, 2],
            },
            r#"{"Send":{"conn":3,"payload":[1,2]}}"#,
        );
        assert_wire(
            &ConnCommand::CloseConn { conn: 3 },
            r#"{"CloseConn":{"conn":3}}"#,
        );
        assert_wire(
            &ConnCommand::CloseKey {
                key: "ws://server".to_string(),
            },
            r#"{"CloseKey":{"key":"ws://server"}}"#,
        );
        // Both NetInbound variants.
        assert_wire(
            &NetInbound::HttpResponse {
                token: 7,
                status: 200,
                body: b"ok".to_vec(),
            },
            r#"{"HttpResponse":{"token":7,"status":200,"body":[111,107]}}"#,
        );
        assert_wire(
            &NetInbound::HttpError {
                token: 7,
                message: "timeout".to_string(),
            },
            r#"{"HttpError":{"token":7,"message":"timeout"}}"#,
        );
    }

    #[test]
    fn audio_boundary_is_pinned() {
        // The one-shot command in its fullest form (completion token + spatial
        // position — Audio.playThen / Audio.playAt).
        assert_wire(
            &AudioCommand::PlayOneShot {
                token: Some(5),
                sound: "laser.wav".to_string(),
                gain: 0.5,
                position: Some([1.0, 2.0, 3.0]),
            },
            r#"{"PlayOneShot":{"token":5,"sound":"laser.wav","gain":0.5,"position":[1.0,2.0,3.0]}}"#,
        );
        // A command serialized before `position` existed must still decode
        // (serde(default)).
        let legacy: AudioCommand = serde_json::from_str(
            r#"{"PlayOneShot":{"token":null,"sound":"laser.wav","gain":1.0}}"#,
        )
        .unwrap();
        assert_eq!(
            legacy,
            AudioCommand::PlayOneShot {
                token: None,
                sound: "laser.wav".to_string(),
                gain: 1.0,
                position: None,
            }
        );

        let scene = AudioScene::new(vec![
            AudioSource::ambient("bed".to_string(), "wind.ogg".to_string()),
            AudioSource::at(
                "fountain".to_string(),
                "water.ogg".to_string(),
                1.0,
                0.0,
                2.0,
            ),
        ]);
        assert_wire(
            &scene,
            r#"{"sources":[{"key":"bed","sound":"wind.ogg","gain":1.0,"position":null},{"key":"fountain","sound":"water.ogg","gain":1.0,"position":[1.0,0.0,2.0]}]}"#,
        );
        // The exact hop the runtimes use (audio_scene_json).
        let back: AudioScene = serde_json::from_str(&crate::audio::scene_to_json(&scene)).unwrap();
        assert_eq!(scene, back);
    }

    // The UI-interaction event (docs/ui-interaction.md U2): slot-addressed,
    // one variant per widget kind. Crosses the debug-server wire and the
    // recorder's event log.
    #[test]
    fn ui_event_is_pinned() {
        use crate::ui::{UiEvent, UiEventKind};

        assert_wire(
            &UiEvent {
                slot: 0,
                kind: UiEventKind::Clicked,
            },
            r#"{"slot":0,"kind":"Clicked"}"#,
        );
        assert_wire(
            &UiEvent {
                slot: 2,
                kind: UiEventKind::SliderChanged(0.5),
            },
            r#"{"slot":2,"kind":{"SliderChanged":0.5}}"#,
        );
        assert_wire(
            &UiEvent {
                slot: 1,
                kind: UiEventKind::TextChanged("hi".to_string()),
            },
            r#"{"slot":1,"kind":{"TextChanged":"hi"}}"#,
        );
    }

    #[test]
    fn ui_view_is_pinned() {
        let view = View::Panel {
            anchor: Anchor::TopRight,
            child: Box::new(View::Column(vec![
                View::Text {
                    text: "score: 10".to_string(),
                    color: [255, 255, 0],
                    font: None,
                },
                View::Empty,
            ])),
        };
        // View doesn't derive PartialEq, so pin the encode side directly and
        // check the decode side re-encodes identically.
        let expected = r#"{"Panel":{"anchor":"TopRight","child":{"Column":[{"Text":{"text":"score: 10","color":[255,255,0],"font":null}},"Empty"]}}}"#;
        assert_eq!(serde_json::to_string(&view).unwrap(), expected);
        let back: View = serde_json::from_str(expected).unwrap();
        assert_eq!(serde_json::to_string(&back).unwrap(), expected);

        // A Text serialized before the optional `font` field existed must
        // still decode (serde(default)).
        let legacy: View =
            serde_json::from_str(r#"{"Text":{"text":"hi","color":[1,2,3]}}"#).unwrap();
        assert_json_stable(&legacy);

        // The interactive widgets (docs/ui-interaction.md U3/U4): slot-stamped,
        // handlers kept producer-side so the tree stays serializable.
        let button = View::Button {
            slot: 0,
            label: "Reset".to_string(),
        };
        let expected = r#"{"Button":{"slot":0,"label":"Reset"}}"#;
        assert_eq!(serde_json::to_string(&button).unwrap(), expected);
        let back: View = serde_json::from_str(expected).unwrap();
        assert_eq!(serde_json::to_string(&back).unwrap(), expected);

        let slider = View::Slider {
            slot: 1,
            min: 0.0,
            max: 10.0,
            value: 2.5,
        };
        let expected = r#"{"Slider":{"slot":1,"min":0.0,"max":10.0,"value":2.5}}"#;
        assert_eq!(serde_json::to_string(&slider).unwrap(), expected);
        let back: View = serde_json::from_str(expected).unwrap();
        assert_eq!(serde_json::to_string(&back).unwrap(), expected);

        let text_input = View::TextInput {
            slot: 2,
            value: "hi".to_string(),
        };
        let expected = r#"{"TextInput":{"slot":2,"value":"hi"}}"#;
        assert_eq!(serde_json::to_string(&text_input).unwrap(), expected);
        let back: View = serde_json::from_str(expected).unwrap();
        assert_eq!(serde_json::to_string(&back).unwrap(), expected);

        // v24: a disabled subtree and a meter.
        let disabled = View::Disabled(Box::new(button));
        let expected = r#"{"Disabled":{"Button":{"slot":0,"label":"Reset"}}}"#;
        assert_eq!(serde_json::to_string(&disabled).unwrap(), expected);
        assert_eq!(serde_json::from_str::<View>(expected).unwrap(), disabled);
        let progress = View::Progress { fraction: 0.25 };
        let expected = r#"{"Progress":{"fraction":0.25}}"#;
        assert_eq!(serde_json::to_string(&progress).unwrap(), expected);
        assert_eq!(serde_json::from_str::<View>(expected).unwrap(), progress);
    }
}
