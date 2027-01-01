use serde::{Deserialize, Serialize};

use crate::TrackingPose;

/// Runtime-owned input sampled for one fixed simulation step.
///
/// Keyboard and mouse retain their event entry points, while this plain-data
/// snapshot exposes both levels and de-duplicated transitions through the
/// extensible shell → producer seam. XR, gamepad, and touch are typed device
/// domains; further devices add sibling fields without turning device
/// capabilities into stringly-typed maps or adding target-specific producer
/// methods.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct InputSnapshot {
    /// Keys currently held, in canonical discriminant order.
    pub held_keys: Vec<Key>,
    /// Keys whose level changed from up to down since the previous simulation
    /// step, in canonical discriminant order.
    #[serde(default)]
    pub pressed_keys: Vec<Key>,
    /// Keys whose level changed from down to up since the previous simulation
    /// step, in canonical discriminant order.
    #[serde(default)]
    pub released_keys: Vec<Key>,
    /// Last known mouse position and the logical surface extent sharing its
    /// coordinate space.
    pub mouse: MouseSnapshot,
    /// Live XR tracking/controller state when the target supplies it.
    ///
    /// Omitted rather than serialized as `null` on non-XR targets, preserving
    /// the existing desktop `/state` wire shape.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xr: Option<XrInputSnapshot>,
    /// Live state of the primary connected gamepad when the target supplies
    /// one. `None` means no pad is connected — a capability signal, so a game
    /// can key control hints off it.
    ///
    /// Omitted rather than serialized as `null` when absent, like `xr`.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gamepad: Option<GamepadSnapshot>,
    /// Live touch contacts when the target supplies them. `Some` signals
    /// touch CAPABILITY (a touch surface exists), so a game can decide to
    /// show touch UI; an idle touchscreen is `Some` with empty lists, and
    /// `None` means no touch surface at all. The web shell declares
    /// capability up front on touch-capable devices (`maxTouchPoints > 0`)
    /// and folds the page's touch events through the shared reducer; desktop
    /// has no touch hardware source, so there the domain exists only while
    /// debug-injected.
    ///
    /// Omitted rather than serialized as `null` when absent, like `xr`.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub touch: Option<TouchSnapshot>,
}

/// One touch contact in the same top-left-origin logical coordinate space as
/// [`MouseSnapshot`] (window points natively, CSS pixels on web; fractional
/// `f32`, unlike the mouse's integer point). `id` is a small shell-assigned
/// ordinal stable for the contact's lifetime — shells remap the platform's
/// arbitrary identifiers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(default, deny_unknown_fields)]
pub struct TouchPoint {
    pub id: u32,
    pub x: f32,
    pub y: f32,
}

/// Touch levels and this step's de-duplicated transitions.
///
/// `touches` are the active contacts at their current positions — the level
/// complement of the edge lists, exactly the keyboard's
/// `held`/`pressed`/`released` contract: `pressed`/`released` survive render
/// frames with no simulation step, are consumed by the first catch-up step,
/// and are empty on later substeps. A quick tap can appear in both edge
/// lists while `touches` no longer carries the contact. A cancelled contact
/// (the platform stole the gesture) reports through `released` — a touch
/// never leaks held.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(default, deny_unknown_fields)]
pub struct TouchSnapshot {
    pub touches: Vec<TouchPoint>,
    pub pressed: Vec<TouchPoint>,
    pub released: Vec<TouchPoint>,
}

/// One touch contact transition at the shell boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum TouchPhase {
    /// A new contact landed.
    Begin,
    /// An active contact moved.
    Move,
    /// A contact lifted normally.
    End,
    /// The platform stole the contact (gesture navigation, an alert…).
    /// Delivered to games as a release — never a silently vanished contact.
    Cancel,
}

impl TouchPhase {
    /// The phase for a wire scalar — the ONE decoder for the numeric encoding
    /// page input bridges use (0 begin, 1 move, 2 end, 3 cancel), pinned by
    /// `touch_phase_from_i32_round_trips` so reordering the enum cannot
    /// silently remap a bridge. `None` for anything else — the event drops.
    pub fn from_i32(value: i32) -> Option<TouchPhase> {
        match value {
            0 => Some(TouchPhase::Begin),
            1 => Some(TouchPhase::Move),
            2 => Some(TouchPhase::End),
            3 => Some(TouchPhase::Cancel),
            _ => None,
        }
    }
}

/// Last known mouse position in logical shell coordinates, the matching
/// surface extent, held buttons, and this step's button transitions.
///
/// Desktop supplies GLFW window points and web supplies CSS pixels. Keeping
/// the extent beside the position makes pointer mapping independent of
/// framebuffer/Retina scale.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct MouseSnapshot {
    pub x: i32,
    pub y: i32,
    /// Logical width in the same coordinate space as [`Self::x`].
    #[serde(default)]
    pub surface_width: u32,
    /// Logical height in the same coordinate space as [`Self::y`].
    #[serde(default)]
    pub surface_height: u32,
    /// Buttons held right now — the level complement of the `mouseButton`
    /// edges. Defaulted on the wire so an older `/state` capture (and a
    /// hand-written debug injection) still deserializes.
    #[serde(default)]
    pub buttons: MouseButtons,
    /// Buttons whose level changed from up to down since the previous
    /// simulation step.
    #[serde(default)]
    pub pressed: MouseButtons,
    /// Buttons whose level changed from down to up since the previous
    /// simulation step.
    #[serde(default)]
    pub released: MouseButtons,
}

/// A fixed set of modeled mouse buttons.
///
/// A record rather than a `Vec<MouseButton>`: buttons are a tiny fixed set,
/// and a game asks a named question (`snapshot.mouse.buttons.left` or
/// `snapshot.mouse.pressed.left`) rather than iterating them. Further buttons
/// (back/forward) can join as sibling fields.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct MouseButtons {
    pub left: bool,
    pub right: bool,
    pub middle: bool,
}

impl MouseButtons {
    /// Set one named member. `MouseButton::Unknown` (a platform button Functor
    /// does not model) leaves the set untouched.
    pub fn set(&mut self, button: MouseButton, is_down: bool) {
        match button {
            MouseButton::Left => self.left = is_down,
            MouseButton::Right => self.right = is_down,
            MouseButton::Middle => self.middle = is_down,
            MouseButton::Unknown => {}
        }
    }

    /// Whether `button` is currently held.
    pub fn is_down(&self, button: MouseButton) -> bool {
        match button {
            MouseButton::Left => self.left,
            MouseButton::Right => self.right,
            MouseButton::Middle => self.middle,
            MouseButton::Unknown => false,
        }
    }
}

/// Transient keyboard and mouse transitions waiting for the next fixed
/// simulation step.
///
/// Shells retain one accumulator across render frames, copy it into the first
/// fixed-step [`InputSnapshot`], then clear it. This makes a transition
/// deterministic when rendering and simulation run at different rates:
/// zero-step render frames cannot lose it, while catch-up substeps cannot
/// repeat it. Each control is a set, not an event count — a down/up/down burst
/// may appear in both halves while the separately sampled held level records
/// the final state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InputEdges {
    pressed_keys: Vec<Key>,
    released_keys: Vec<Key>,
    pressed_mouse: MouseButtons,
    released_mouse: MouseButtons,
    pressed_touches: Vec<TouchPoint>,
    released_touches: Vec<TouchPoint>,
}

impl InputEdges {
    /// Record an actual keyboard level transition, ignoring unknown keys and
    /// unchanged levels (including native OS repeat).
    pub fn key_transition(&mut self, key: Key, was_down: bool, is_down: bool) {
        if key == Key::Unknown || was_down == is_down {
            return;
        }
        let keys = if is_down {
            &mut self.pressed_keys
        } else {
            &mut self.released_keys
        };
        if let Err(index) = keys.binary_search(&key) {
            keys.insert(index, key);
        }
    }

    /// Record an actual modeled mouse-button level transition.
    pub fn mouse_transition(&mut self, button: MouseButton, was_down: bool, is_down: bool) {
        if button == MouseButton::Unknown || was_down == is_down {
            return;
        }
        if is_down {
            self.pressed_mouse.set(button, true);
        } else {
            self.released_mouse.set(button, true);
        }
    }

    /// Record a touch-contact edge. De-duplicated by id: a repeated begin (or
    /// end) for a contact already in the list updates its position instead of
    /// duplicating the entry.
    fn touch_transition(&mut self, point: TouchPoint, is_down: bool) {
        let edges = if is_down {
            &mut self.pressed_touches
        } else {
            &mut self.released_touches
        };
        upsert_touch_point(edges, point);
    }

    /// Copy the pending transitions into a step snapshot.
    pub fn apply_to(&self, snapshot: &mut InputSnapshot) {
        snapshot.pressed_keys.clone_from(&self.pressed_keys);
        snapshot.released_keys.clone_from(&self.released_keys);
        snapshot.mouse.pressed = self.pressed_mouse;
        snapshot.mouse.released = self.released_mouse;
        // Touch edges land inside the optional domain. A tap that began and
        // ended between steps still must reach the game, so pending edges
        // materialize the domain even when no contact is currently held.
        if let Some(touch) = snapshot.touch.as_mut() {
            touch.pressed.clone_from(&self.pressed_touches);
            touch.released.clone_from(&self.released_touches);
        } else if !self.pressed_touches.is_empty() || !self.released_touches.is_empty() {
            snapshot.touch = Some(TouchSnapshot {
                touches: Vec::new(),
                pressed: self.pressed_touches.clone(),
                released: self.released_touches.clone(),
            });
        }
    }

    /// Clear consumed transitions while retaining key-vector capacity for the
    /// next burst.
    pub fn clear(&mut self) {
        self.pressed_keys.clear();
        self.released_keys.clear();
        self.pressed_mouse = MouseButtons::default();
        self.released_mouse = MouseButtons::default();
        self.pressed_touches.clear();
        self.released_touches.clear();
    }
}

impl InputSnapshot {
    /// Count `releases` among this step's edges.
    pub fn add_releases(&mut self, releases: &[RecordedInput]) {
        for release in releases {
            match release {
                RecordedInput::Key { code, .. } => {
                    let key = Key::from_i32(*code).unwrap_or(Key::Unknown);
                    if let Err(at) = self.released_keys.binary_search(&key) {
                        self.released_keys.insert(at, key);
                    }
                }
                RecordedInput::MouseButton { button, .. } => {
                    if let Some(button) = MouseButton::from_i32(*button) {
                        self.mouse.released.set(button, true);
                    }
                }
                _ => {}
            }
        }
    }

    /// Remove already-consumed edge fields while preserving continuously
    /// sampled levels and poses.
    pub fn clear_edges(&mut self) {
        self.pressed_keys.clear();
        self.released_keys.clear();
        self.mouse.pressed = MouseButtons::default();
        self.mouse.released = MouseButtons::default();
        if let Some(touch) = self.touch.as_mut() {
            touch.pressed.clear();
            touch.released.clear();
        }
    }
}

/// Fold one keyboard level change into a sampled snapshot.
///
/// `record_edge` separates physical-state recovery from a model-visible
/// transition: shells pass `false` when a release must unstick a paused or
/// suppressed input level without inventing an edge the game never received.
/// Returns whether the modeled level actually changed.
pub fn apply_key_transition_to_snapshot(
    snapshot: &mut InputSnapshot,
    edges: &mut InputEdges,
    key: Key,
    is_down: bool,
    record_edge: bool,
) -> bool {
    if key == Key::Unknown {
        return false;
    }
    let index = snapshot.held_keys.binary_search(&key);
    let was_down = index.is_ok();
    if was_down == is_down {
        return false;
    }
    match index {
        Ok(index) => {
            snapshot.held_keys.remove(index);
        }
        Err(index) => {
            snapshot.held_keys.insert(index, key);
        }
    }
    if record_edge {
        edges.key_transition(key, was_down, is_down);
    }
    true
}

/// Fold one modeled mouse-button level change into a sampled snapshot.
///
/// See [`apply_key_transition_to_snapshot`] for `record_edge`'s recovery-only
/// semantics. Returns whether the level actually changed.
pub fn apply_mouse_transition_to_snapshot(
    snapshot: &mut InputSnapshot,
    edges: &mut InputEdges,
    button: MouseButton,
    is_down: bool,
    record_edge: bool,
) -> bool {
    if button == MouseButton::Unknown {
        return false;
    }
    let was_down = snapshot.mouse.buttons.is_down(button);
    if was_down == is_down {
        return false;
    }
    snapshot.mouse.buttons.set(button, is_down);
    if record_edge {
        edges.mouse_transition(button, was_down, is_down);
    }
    true
}

/// Insert or reposition an id-keyed point. Returns whether it was NEWLY
/// inserted (a repeated begin repositions without a second press edge).
fn upsert_touch_point(points: &mut Vec<TouchPoint>, point: TouchPoint) -> bool {
    match points.iter_mut().find(|p| p.id == point.id) {
        Some(existing) => {
            *existing = point;
            false
        }
        None => {
            points.push(point);
            true
        }
    }
}

/// Fold one touch-contact transition into shell-held touch level state.
///
/// The ONE reducer every shell (web events, debug injection) shares, so live
/// input and replay cannot drift. `touch` is the shell's persistent level
/// state: `Begin` adds the contact (materializing the domain — receiving a
/// touch event IS the capability signal), `Move` repositions it, `End` and
/// `Cancel` remove it. Edges record like keyboard edges — de-duplicated, a
/// `Cancel` reporting through `released` so a stolen gesture never leaks a
/// held contact. A `Begin` on an id already held means a release was lost
/// (ids are reused ordinals): it records an implicit release at the stale
/// position and a fresh press, so neither contact is swallowed.
/// `record_edge` follows [`apply_key_transition_to_snapshot`]'s recovery-only
/// semantics: shells pass `false` when clearing suppressed input's physical
/// levels (a release during a paused scrub) without inventing an edge the
/// game never received. Returns whether the level state actually changed.
pub fn apply_touch_transition(
    touch: &mut Option<TouchSnapshot>,
    edges: &mut InputEdges,
    phase: TouchPhase,
    point: TouchPoint,
    record_edge: bool,
) -> bool {
    match phase {
        TouchPhase::Begin => {
            let touch = touch.get_or_insert_with(TouchSnapshot::default);
            match touch.touches.iter_mut().find(|p| p.id == point.id) {
                Some(existing) => {
                    if record_edge {
                        edges.touch_transition(*existing, false);
                        edges.touch_transition(point, true);
                    }
                    *existing = point;
                }
                None => {
                    touch.touches.push(point);
                    if record_edge {
                        edges.touch_transition(point, true);
                    }
                }
            }
            true
        }
        TouchPhase::Move => match touch
            .as_mut()
            .and_then(|t| t.touches.iter_mut().find(|p| p.id == point.id))
        {
            Some(existing) => {
                *existing = point;
                true
            }
            None => false,
        },
        TouchPhase::End | TouchPhase::Cancel => {
            let Some(levels) = touch.as_mut() else {
                return false;
            };
            let Some(index) = levels.touches.iter().position(|p| p.id == point.id) else {
                return false;
            };
            levels.touches.remove(index);
            if record_edge {
                edges.touch_transition(point, false);
            }
            true
        }
    }
}

/// One frame of XR input in the tracking rig's local coordinates.
///
/// Poses are relative to the center-eye reference captured when the authored
/// camera rig is established: +X right, +Y up, -Z forward. Keeping them
/// rig-local lets a pure game map them through its current authored camera
/// without a one-frame mismatch when locomotion moves that camera.
///
/// Deserialization defaults every missing field (no head pose, both hands
/// inactive), so a debug-injected sample (`POST /input` `{"type":"xr",…}`) can
/// name only the hand and controls it drives.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(default, deny_unknown_fields)]
pub struct XrInputSnapshot {
    /// Optional synchronized rig-local skeleton. Omitted on tracking loss.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Box<XrBodySnapshot>>,
    /// Center-eye pose relative to the rig reference.
    pub head: Option<TrackingPose>,
    pub left: XrControllerSnapshot,
    pub right: XrControllerSnapshot,
}

/// A valid position and rotation are independent. Missing components are invalid.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(default, deny_unknown_fields)]
pub struct XrBodyJoint {
    pub position: Option<[f32; 3]>,
    pub orientation: Option<[f32; 4]>,
    pub position_tracked: bool,
    pub orientation_tracked: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum BodyFidelity {
    #[default]
    Unknown,
    Low,
    High,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(default, deny_unknown_fields)]
pub struct XrBodySnapshot {
    pub confidence: f32,
    pub fidelity: BodyFidelity,
    pub joints: XrBodyJoints,
}

// Declare wire fields and their Functor record names together. A partial
// injected sample leaves every omitted joint invalid.
macro_rules! body_joints {
    ($($field:ident => $name:ident),+ $(,)?) => {
        #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
        #[cfg_attr(feature = "ts", derive(ts_rs::TS))]
        #[serde(default, deny_unknown_fields)]
        pub struct XrBodyJoints {
            $(pub $field: XrBodyJoint,)+
        }

        impl XrBodyJoints {
            fn value(&self) -> functor_lang::Value {
                record([$( (stringify!($name), self.$field.value()), )+])
            }
        }
    };
}

body_joints! {
    root => root,
    hips => hips,
    spine_lower => spineLower,
    spine_middle => spineMiddle,
    spine_upper => spineUpper,
    chest => chest,
    neck => neck,
    head => head,
    left_shoulder => leftShoulder,
    left_scapula => leftScapula,
    left_upper_arm => leftUpperArm,
    left_elbow => leftElbow,
    left_wrist_twist => leftWristTwist,
    right_shoulder => rightShoulder,
    right_scapula => rightScapula,
    right_upper_arm => rightUpperArm,
    right_elbow => rightElbow,
    right_wrist_twist => rightWristTwist,
    left_palm => leftPalm,
    left_wrist => leftWrist,
    left_thumb_metacarpal => leftThumbMetacarpal,
    left_thumb_proximal => leftThumbProximal,
    left_thumb_distal => leftThumbDistal,
    left_thumb_tip => leftThumbTip,
    left_index_metacarpal => leftIndexMetacarpal,
    left_index_proximal => leftIndexProximal,
    left_index_intermediate => leftIndexIntermediate,
    left_index_distal => leftIndexDistal,
    left_index_tip => leftIndexTip,
    left_middle_metacarpal => leftMiddleMetacarpal,
    left_middle_proximal => leftMiddleProximal,
    left_middle_intermediate => leftMiddleIntermediate,
    left_middle_distal => leftMiddleDistal,
    left_middle_tip => leftMiddleTip,
    left_ring_metacarpal => leftRingMetacarpal,
    left_ring_proximal => leftRingProximal,
    left_ring_intermediate => leftRingIntermediate,
    left_ring_distal => leftRingDistal,
    left_ring_tip => leftRingTip,
    left_little_metacarpal => leftLittleMetacarpal,
    left_little_proximal => leftLittleProximal,
    left_little_intermediate => leftLittleIntermediate,
    left_little_distal => leftLittleDistal,
    left_little_tip => leftLittleTip,
    right_palm => rightPalm,
    right_wrist => rightWrist,
    right_thumb_metacarpal => rightThumbMetacarpal,
    right_thumb_proximal => rightThumbProximal,
    right_thumb_distal => rightThumbDistal,
    right_thumb_tip => rightThumbTip,
    right_index_metacarpal => rightIndexMetacarpal,
    right_index_proximal => rightIndexProximal,
    right_index_intermediate => rightIndexIntermediate,
    right_index_distal => rightIndexDistal,
    right_index_tip => rightIndexTip,
    right_middle_metacarpal => rightMiddleMetacarpal,
    right_middle_proximal => rightMiddleProximal,
    right_middle_intermediate => rightMiddleIntermediate,
    right_middle_distal => rightMiddleDistal,
    right_middle_tip => rightMiddleTip,
    right_ring_metacarpal => rightRingMetacarpal,
    right_ring_proximal => rightRingProximal,
    right_ring_intermediate => rightRingIntermediate,
    right_ring_distal => rightRingDistal,
    right_ring_tip => rightRingTip,
    right_little_metacarpal => rightLittleMetacarpal,
    right_little_proximal => rightLittleProximal,
    right_little_intermediate => rightLittleIntermediate,
    right_little_distal => rightLittleDistal,
    right_little_tip => rightLittleTip,
    left_hip => leftHip,
    left_knee => leftKnee,
    left_ankle_twist => leftAnkleTwist,
    left_ankle => leftAnkle,
    left_foot_subtalar => leftFootSubtalar,
    left_foot_transverse => leftFootTransverse,
    left_foot_ball => leftFootBall,
    right_hip => rightHip,
    right_knee => rightKnee,
    right_ankle_twist => rightAnkleTwist,
    right_ankle => rightAnkle,
    right_foot_subtalar => rightFootSubtalar,
    right_foot_transverse => rightFootTransverse,
    right_foot_ball => rightFootBall,
}

impl XrBodyJoint {
    fn value(&self) -> functor_lang::Value {
        use functor_lang::Value::Bool;
        record([
            ("position", option_value(self.position.map(position_value))),
            ("orientation", option_value(self.orientation.map(orientation_value))),
            ("positionTracked", Bool(self.position.is_some() && self.position_tracked)),
            ("orientationTracked", Bool(self.orientation.is_some() && self.orientation_tracked)),
        ])
    }
}

impl XrBodySnapshot {
    fn value(&self) -> functor_lang::Value {
        use functor_lang::Value;
        let fidelity = match self.fidelity {
            BodyFidelity::Unknown => "unknown",
            BodyFidelity::Low => "low",
            BodyFidelity::High => "high",
        };
        record([
            ("confidence", Value::Number(self.confidence as f64)),
            ("fidelity", Value::String(fidelity.into())),
            ("joints", self.joints.value()),
        ])
    }
}

/// Target-neutral state for one tracked XR controller.
///
/// `active` reports whether the runtime currently has an input source for the
/// hand. Each pose is independently optional because OpenXR may have buttons
/// while positional tracking is temporarily invalid.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(default, deny_unknown_fields)]
pub struct XrControllerSnapshot {
    pub active: bool,
    pub grip: Option<TrackingPose>,
    pub aim: Option<TrackingPose>,
    pub trigger: f32,
    pub squeeze: f32,
    pub thumbstick: [f32; 2],
    pub primary_pressed: bool,
    pub secondary_pressed: bool,
    pub thumbstick_pressed: bool,
    pub menu_pressed: bool,
}

/// Target-neutral state for the primary connected gamepad, aligned to the
/// standard mapping GLFW (`glfwGetGamepadState`) and the Web Gamepad API
/// share.
///
/// Face buttons are POSITIONAL (`south` is the bottom face button — A on
/// Xbox, Cross on PlayStation, B on Nintendo), because letter names swap
/// between vendors. Sticks are `-1..1` with **up-positive Y**, matching the
/// XR thumbstick convention — a shell that polls a pad must negate GLFW's
/// and the browser's down-positive axes at its boundary. Triggers are
/// `0..1`. Values are raw (no deadzone shaping); games apply their own.
///
/// The desktop windowed shell polls the first standard-mapping pad via GLFW
/// (`desktop_gamepad` in `functor-runtime-desktop`), with debug injection
/// (`POST /input` `{"type":"gamepad",…}`) winning over the poll; the web
/// shell polls the browser Gamepad API each frame (`web_gamepad` in
/// `functor-runtime-web`). Presence is sticky on both: while input is gated
/// (window/document unfocused, clock pinned) a connected pad reads
/// rest-level controls rather than vanishing. Headless has no GLFW instance,
/// so there the domain exists only while injected.
///
/// Levels only, no edge sets: pads are polled, so a press always spans at
/// least one render frame and shows up in at least one sample — games detect
/// edges against their model, exactly as XR games do.
///
/// Deserialization defaults every missing field, so a debug-injected sample
/// (`POST /input` `{"type":"gamepad",…}`) can name only the controls it
/// drives.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(default, deny_unknown_fields)]
pub struct GamepadSnapshot {
    pub left_stick: [f32; 2],
    pub right_stick: [f32; 2],
    pub left_trigger: f32,
    pub right_trigger: f32,
    pub south: bool,
    pub east: bool,
    pub west: bool,
    pub north: bool,
    pub left_bumper: bool,
    pub right_bumper: bool,
    pub left_stick_pressed: bool,
    pub right_stick_pressed: bool,
    pub dpad_up: bool,
    pub dpad_down: bool,
    pub dpad_left: bool,
    pub dpad_right: bool,
    pub start: bool,
    pub select: bool,
}

/// Clamp one device-reported stick pair into the domain convention: `-1..1`,
/// up-positive Y (both GLFW and the browser report down-positive, so `y` is
/// negated here — the ONE statement of that rule). NaN (a duck-typed or
/// broken device value) reads as centered rather than poisoning the model.
fn stick_pair(x: f32, y: f32) -> [f32; 2] {
    let axis = |v: f32| if v.is_nan() { 0.0 } else { v.clamp(-1.0, 1.0) };
    [axis(x), axis(-y)]
}

/// Clamp one trigger into `0..1`; NaN reads as released.
fn unit_trigger(v: f32) -> f32 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(0.0, 1.0)
    }
}

impl GamepadSnapshot {
    /// Build a snapshot from the W3C Gamepad API's `"standard"` mapping — the
    /// web shell's conversion, kept here (IO-free) beside its GLFW twin so
    /// both unit-test natively while the shells just gather raw arrays.
    ///
    /// `axes` are the four standard stick axes with the browser's
    /// down-positive Y (negated to the domain's up-positive convention).
    /// `triggers` are standard buttons 6/7's ANALOG `value`s, already `0..1`.
    /// `buttons` are the 16 standard buttons' `pressed` booleans — indices
    /// 6/7 (the triggers' digital shadows) are ignored in favor of the analog
    /// values, and 16 (guide) has no snapshot field.
    pub fn from_standard_mapping(axes: [f32; 4], triggers: [f32; 2], buttons: [bool; 16]) -> Self {
        GamepadSnapshot {
            left_stick: stick_pair(axes[0], axes[1]),
            right_stick: stick_pair(axes[2], axes[3]),
            left_trigger: unit_trigger(triggers[0]),
            right_trigger: unit_trigger(triggers[1]),
            south: buttons[0],
            east: buttons[1],
            west: buttons[2],
            north: buttons[3],
            left_bumper: buttons[4],
            right_bumper: buttons[5],
            select: buttons[8],
            start: buttons[9],
            left_stick_pressed: buttons[10],
            right_stick_pressed: buttons[11],
            dpad_up: buttons[12],
            dpad_down: buttons[13],
            dpad_left: buttons[14],
            dpad_right: buttons[15],
        }
    }

    /// Build a snapshot from `glfwGetGamepadState` raw arrays — the desktop
    /// shell's conversion. Axes in GLFW order (left X/Y, right X/Y,
    /// left/right trigger), buttons in GLFW order (A, B, X, Y, bumpers, back,
    /// start, guide, thumbs, dpad up/right/down/left); guide is dropped.
    ///
    /// GLFW triggers are `-1..1` with rest at `-1` — but `glfwGetGamepadState`
    /// zero-initializes its axis array and only writes axes the pad's SDL
    /// mapping actually binds, so a pad WITHOUT analog triggers leaves them at
    /// `0.0`, which naive midpoint normalization would report as permanently
    /// half-pulled. An exact `0.0` is therefore treated as rest (a real
    /// mid-pull landing on exactly `0.0` is a measure-zero coincidence
    /// costing at most one frame).
    pub fn from_glfw_mapping(axes: [f32; 6], buttons: [bool; 15]) -> Self {
        let trigger = |v: f32| {
            if v == 0.0 {
                0.0
            } else {
                unit_trigger((v + 1.0) / 2.0)
            }
        };
        GamepadSnapshot {
            left_stick: stick_pair(axes[0], axes[1]),
            right_stick: stick_pair(axes[2], axes[3]),
            left_trigger: trigger(axes[4]),
            right_trigger: trigger(axes[5]),
            south: buttons[0],
            east: buttons[1],
            west: buttons[2],
            north: buttons[3],
            left_bumper: buttons[4],
            right_bumper: buttons[5],
            select: buttons[6],
            start: buttons[7],
            left_stick_pressed: buttons[9],
            right_stick_pressed: buttons[10],
            dpad_up: buttons[11],
            dpad_right: buttons[12],
            dpad_down: buttons[13],
            dpad_left: buttons[14],
        }
    }
}

/// Canonical key identifier shared across the F# <-> Rust boundary and all
/// runtimes (desktop GLFW, web). Producers (e.g. the desktop runtime's
/// `glfw::Key` mapping in `functor-runtime-desktop`) translate their platform
/// key into this enum and pass its `as i32` discriminant across the dylib/wasm
/// boundary. The F# `Input.Key` DU mirrors these discriminants in
/// `Input.ofKeyCode` — keep the two in sync when adding keys.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum Key {
    Unknown = 0,
    A = 1,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    T,
    U,
    V,
    W,
    X,
    Y,
    Z,
    Up,
    Down,
    Left,
    Right,
    Space,
    Enter,
    Escape,
    // The digit row (and numpad, which the shells fold into these). APPENDED
    // — the `as i32` discriminants are the wire representation, so new keys
    // only ever go at the end.
    Num0,
    Num1,
    Num2,
    Num3,
    Num4,
    Num5,
    Num6,
    Num7,
    Num8,
    Num9,
    // Tab, the modifiers (left and right fold into one), function keys and
    // punctuation, named for the US layout's key positions. Command/Super is
    // not a game key: it belongs to the OS and the shell's shortcuts. Nor is
    // the backquote, which toggles the native window's time-travel console.
    Tab,
    Shift,
    Control,
    Alt,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    Minus,
    Equal,
    LeftBracket,
    RightBracket,
    Backslash,
    Semicolon,
    Quote,
    Comma,
    Period,
    Slash,
}

/// Canonical mouse-button identifier shared across every runtime, mirroring
/// [`Key`]: shells translate their platform button (GLFW's
/// `glfw::MouseButton`, the browser's `MouseEvent.button`) into this enum and
/// pass its `as i32` discriminant across the wasm/producer boundary.
///
/// `Unknown = 0` (like `Key`) so an unmodeled platform button decodes to a
/// value the producers drop rather than mis-delivering as `Left`. New buttons
/// only ever go at the END — the discriminants are the wire representation.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum MouseButton {
    Unknown = 0,
    Left = 1,
    Right,
    Middle,
}

impl MouseButton {
    /// All button variants in discriminant order (guarded by
    /// `mouse_button_from_i32_round_trips`).
    pub const ALL: [MouseButton; 4] = [
        MouseButton::Unknown,
        MouseButton::Left,
        MouseButton::Right,
        MouseButton::Middle,
    ];

    /// The button whose `as i32` discriminant equals `value`, if any.
    pub fn from_i32(value: i32) -> Option<MouseButton> {
        MouseButton::ALL.into_iter().find(|b| *b as i32 == value)
    }

    /// Parse the case-insensitive wire spelling used by debug input
    /// (`"left"`, `"Right"`, `"middle"`), so the desktop and device debug
    /// servers accept exactly the same button names.
    pub fn from_name(name: &str) -> Option<MouseButton> {
        match name.to_ascii_lowercase().as_str() {
            "left" => Some(MouseButton::Left),
            "right" => Some(MouseButton::Right),
            "middle" => Some(MouseButton::Middle),
            _ => None,
        }
    }

    /// The button's short display name (`"Left"`) — for human-facing labels
    /// like the web timeline's input markers.
    pub fn name(self) -> String {
        format!("{self:?}")
    }

    /// The built-in `Mouse` module's constructor tag (`"Mouse.Left"`) — the
    /// `Value::Variant` the producers hand a game's `mouseButton` hook. `None`
    /// for `Unknown`, which is never delivered. Keep in sync with
    /// `MOUSE_MODULE_SRC` in `functor_lang::project` (guarded by
    /// `mouse_ctor_tags_cover_the_module` here).
    pub fn ctor_tag(self) -> Option<String> {
        match self {
            MouseButton::Unknown => None,
            _ => Some(format!("Mouse.{self:?}")),
        }
    }
}

/// One recorded input event at the raw boundary scalars — pre-`Key::from_i32`,
/// pre-name-formatting — so a replay re-runs the *identical* path the live
/// frame took (docs/time-travel.md, "The event log"). It is PLAIN DATA — `Copy`
/// scalars holding no `Rc`/closure into the old module — which is exactly why
/// the frame-indexed input log survives a hot reload even though the
/// closure-holding model snapshots do not. Both shells buffer these in
/// `key_event`/`mouse_move`/`mouse_wheel` and flush a frame's worth into the
/// recorder; the forward-step replays them. (`Serialize`/`Deserialize` are
/// `GET /input-log`'s `events`, which `run native --replay-input` replays.)
/// (Not `Copy`: `UiEvent` can carry a text payload.)
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum RecordedInput {
    /// A keyboard event carrying the raw `Key as i32` code (not the resolved
    /// `Key`), so replay re-runs `Key::from_i32` exactly as the live path does.
    Key { code: i32, is_down: bool },
    /// A pointer position in logical window points (GLFW points natively, CSS
    /// pixels on web), matching `Input.mouse.x` / `.y` rather than framebuffer
    /// pixels.
    MouseMove { x: i32, y: i32 },
    /// A wheel notch (±1 per notch).
    MouseWheel { delta: i32 },
    /// A mouse-button edge carrying the raw `MouseButton as i32` code, so
    /// replay re-runs `MouseButton::from_i32` exactly as the live path does.
    MouseButton { button: i32, is_down: bool },
    /// A touch-contact transition carrying its raw scalars, so a shell input
    /// bridge (the web page's touch listeners) and replay run the same
    /// reducer path ([`apply_touch_transition`]).
    Touch {
        phase: TouchPhase,
        id: u32,
        x: f32,
        y: f32,
    },
    /// The continuously sampled input delivered before one simulation tick.
    ///
    /// Unlike edge events above, this is recorded every tick whose game
    /// defines `sampledInput`: held controls, fixed-step transitions, and
    /// tracked poses can drive pure game logic, and replay re-runs the same
    /// hook with the same sample. Projection clears transitions after that
    /// step while carrying continuous levels/poses.
    // Box the dense payload so adding sampled input does not inflate every
    // legacy key/mouse/UI event stored in the sparse session log.
    Snapshot(Box<InputSnapshot>),
    /// An interaction on an interactive UI widget (slot-addressed — see
    /// [`crate::ui::UiEvent`]). Replay rebuilds the frame's handler table from
    /// `ui(model)` and re-delivers, so UI-driven model changes replay too.
    UiEvent(crate::ui::UiEvent),
    /// An interaction on a webview element (`Attr.onClick` / `Attr.onInput`).
    /// Same event shape as [`RecordedInput::UiEvent`], but its OWN variant:
    /// slots address the `webview(model)` handler table, so replay must
    /// rebuild and resolve against that table — not the `ui` one.
    WebviewEvent(crate::ui::UiEvent),
}

impl Key {
    /// All key variants in discriminant order. Keep in sync with the enum above
    /// (guarded by `from_i32_round_trips`).
    pub const ALL: [Key; 70] = [
        Key::Unknown,
        Key::A,
        Key::B,
        Key::C,
        Key::D,
        Key::E,
        Key::F,
        Key::G,
        Key::H,
        Key::I,
        Key::J,
        Key::K,
        Key::L,
        Key::M,
        Key::N,
        Key::O,
        Key::P,
        Key::Q,
        Key::R,
        Key::S,
        Key::T,
        Key::U,
        Key::V,
        Key::W,
        Key::X,
        Key::Y,
        Key::Z,
        Key::Up,
        Key::Down,
        Key::Left,
        Key::Right,
        Key::Space,
        Key::Enter,
        Key::Escape,
        Key::Num0,
        Key::Num1,
        Key::Num2,
        Key::Num3,
        Key::Num4,
        Key::Num5,
        Key::Num6,
        Key::Num7,
        Key::Num8,
        Key::Num9,
        Key::Tab,
        Key::Shift,
        Key::Control,
        Key::Alt,
        Key::F1,
        Key::F2,
        Key::F3,
        Key::F4,
        Key::F5,
        Key::F6,
        Key::F7,
        Key::F8,
        Key::F9,
        Key::F10,
        Key::F11,
        Key::F12,
        Key::Minus,
        Key::Equal,
        Key::LeftBracket,
        Key::RightBracket,
        Key::Backslash,
        Key::Semicolon,
        Key::Quote,
        Key::Comma,
        Key::Period,
        Key::Slash,
    ];

    /// The key whose `as i32` discriminant equals `value`, if any. The inverse
    /// of `key as i32` (which is how key codes cross the dylib/wasm boundary).
    pub fn from_i32(value: i32) -> Option<Key> {
        Key::ALL.into_iter().find(|k| *k as i32 == value)
    }

    /// Parse the case-insensitive wire/display spelling used by debug input
    /// (`"w"`, `"Up"`, `"space"`, `"f1"`, a bare digit, or any variant's
    /// name). Keeping this beside the
    /// canonical enum makes desktop and device debug servers accept exactly
    /// the same key names.
    pub fn from_name(name: &str) -> Option<Key> {
        let name = name.to_ascii_lowercase();
        if name.len() == 1 {
            let byte = name.as_bytes()[0];
            if byte.is_ascii_lowercase() {
                return Key::from_i32((byte - b'a') as i32 + Key::A as i32);
            }
            if byte.is_ascii_digit() {
                return Key::from_i32((byte - b'0') as i32 + Key::Num0 as i32);
            }
        }
        // Any other key by its variant's name: `up`, `tab`, `f1`, `leftbracket`.
        Key::ALL
            .into_iter()
            .skip(1)
            .find(|k| format!("{k:?}").eq_ignore_ascii_case(&name))
    }

    /// The key's short display name — `"W"`, `"Up"`, `"Space"`, bare digits
    /// (`"1"`, not `"Num1"`) — for human-facing labels like the web timeline's
    /// input markers. Games no longer see this: the `input` hook receives the
    /// built-in `Key` module's variant (see [`Key::ctor_tag`]).
    pub fn name(self) -> String {
        let digit = self as i32 - Key::Num0 as i32;
        if (0..=9).contains(&digit) {
            digit.to_string()
        } else {
            format!("{self:?}")
        }
    }

    /// The built-in `Key` module's constructor tag for this key (`"Key.W"`,
    /// `"Key.Num0"`) — the `Value::Variant` ctor the producers hand a game's
    /// `input` hook. `None` for `Unknown`, which is never delivered. Keep in
    /// sync with `KEY_MODULE_SRC` in `functor_lang::project` (guarded by that
    /// crate's tests and `ctor_tags_cover_the_module` here).
    pub fn ctor_tag(self) -> Option<String> {
        match self {
            Key::Unknown => None,
            _ => Some(format!("Key.{self:?}")),
        }
    }
}

/// The `Value` a game's `input` hook receives for a raw key code: the built-in
/// `Key` module's variant (`Key.W`). `None` for an unrecognized code or
/// `Key::Unknown` — the event is dropped, never delivered. The ONE conversion
/// every delivery path shares (desktop, web, and the time-travel replay in
/// `functor_lang_producer`), so live input and replay cannot drift.
pub fn key_input_value(code: i32) -> Option<functor_lang::Value> {
    let tag = Key::from_i32(code)?.ctor_tag()?;
    Some(functor_lang::Value::Variant {
        ctor: std::rc::Rc::from(tag.as_str()),
        args: std::rc::Rc::new(Vec::new()),
    })
}

/// The `Value` a game's `mouseButton` hook receives for a raw button code: the
/// built-in `Mouse` module's variant (`Mouse.Left`). `None` for an
/// unrecognized code or `MouseButton::Unknown` — the event is dropped, never
/// delivered. The mouse twin of [`key_input_value`], and likewise the ONE
/// conversion every delivery path shares (desktop, web, debug injection, and
/// the time-travel replay), so live input and replay cannot drift.
pub fn mouse_button_input_value(code: i32) -> Option<functor_lang::Value> {
    let tag = MouseButton::from_i32(code)?.ctor_tag()?;
    Some(functor_lang::Value::Variant {
        ctor: std::rc::Rc::from(tag.as_str()),
        args: std::rc::Rc::new(Vec::new()),
    })
}

pub(crate) fn record(
    fields: impl IntoIterator<Item = (&'static str, functor_lang::Value)>,
) -> functor_lang::Value {
    functor_lang::Value::Record(std::rc::Rc::new(
        fields
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect(),
    ))
}

pub(crate) fn option_value(value: Option<functor_lang::Value>) -> functor_lang::Value {
    match value {
        Some(value) => functor_lang::Value::Variant {
            ctor: std::rc::Rc::from("Option.Some"),
            args: std::rc::Rc::new(vec![value]),
        },
        None => functor_lang::Value::Variant {
            ctor: std::rc::Rc::from("Option.None"),
            args: std::rc::Rc::new(Vec::new()),
        },
    }
}

fn position_value([x, y, z]: [f32; 3]) -> functor_lang::Value {
    use functor_lang::Value::Number;
    record([("x", Number(x as f64)), ("y", Number(y as f64)), ("z", Number(z as f64))])
}

fn orientation_value([x, y, z, w]: [f32; 4]) -> functor_lang::Value {
    use functor_lang::Value::Number;
    record([
        ("x", Number(x as f64)),
        ("y", Number(y as f64)),
        ("z", Number(z as f64)),
        ("w", Number(w as f64)),
    ])
}

/// Convert one rig-local tracking pose into the plain-data Input.pose record.
pub fn tracking_pose_value(pose: TrackingPose) -> functor_lang::Value {
    record([
        ("position", position_value(pose.position)),
        ("orientation", orientation_value(pose.orientation)),
    ])
}

/// One named field of a plain-data record; `what` names the record type in
/// errors (`Input.pose is missing `position``).
fn record_field<'a>(
    value: &'a functor_lang::Value,
    what: &str,
    name: &str,
) -> Result<&'a functor_lang::Value, String> {
    let functor_lang::Value::Record(fields) = value else {
        return Err(format!("expected an {what} record, got {}", value.kind_name()));
    };
    fields
        .iter()
        .find_map(|(field, value)| (field == name).then_some(value))
        .ok_or_else(|| format!("{what} is missing `{name}`"))
}

/// A finite number field as f32; `name` is its dotted path for errors.
fn finite_number(value: &functor_lang::Value, what: &str, name: &str) -> Result<f32, String> {
    match value {
        functor_lang::Value::Number(value) if (*value as f32).is_finite() => Ok(*value as f32),
        functor_lang::Value::Number(value) => {
            Err(format!("{what} `{name}` must be finite, got {value}"))
        }
        other => Err(format!(
            "{what} `{name}` must be a number, got {}",
            other.kind_name()
        )),
    }
}

/// The `{x, y, z}` record in field `name`; errors name `name.axis`.
fn point3_field(value: &functor_lang::Value, what: &str, name: &str) -> Result<[f32; 3], String> {
    let point = record_field(value, what, name)?;
    let functor_lang::Value::Record(_) = point else {
        return Err(format!(
            "{what} `{name}` must be an Input.point3 record, got {}",
            point.kind_name()
        ));
    };
    let axis = |axis: &str| {
        let field = format!("{name}.{axis}");
        let value = record_field(point, what, axis).map_err(|_| format!("{what} is missing `{field}`"))?;
        finite_number(value, what, &field)
    };
    Ok([axis("x")?, axis("y")?, axis("z")?])
}

/// Decode the plain-data `Input.pose` record accepted by camera-rig helpers.
pub fn tracking_pose_from_value(value: &functor_lang::Value) -> Result<TrackingPose, String> {
    const WHAT: &str = "Input.pose";
    let position = point3_field(value, WHAT, "position")?;
    let orientation = record_field(value, WHAT, "orientation")?;
    let number = |name: &str| {
        finite_number(
            record_field(orientation, WHAT, name)?,
            WHAT,
            &format!("orientation.{name}"),
        )
    };
    Ok(TrackingPose::new(
        position,
        [number("x")?, number("y")?, number("z")?, number("w")?],
    ))
}

/// Decode the plain-data `Camera3D.mappedPose` record (`position`, `forward`,
/// `up`, each an `Input.point3`) that `Camera3D.fromPose` and `Scene.atPose` accept.
pub fn mapped_pose_from_value(
    value: &functor_lang::Value,
) -> Result<crate::MappedTrackingPose, String> {
    const WHAT: &str = "Camera3D.mappedPose";
    Ok(crate::MappedTrackingPose {
        position: point3_field(value, WHAT, "position")?,
        forward: point3_field(value, WHAT, "forward")?,
        up: point3_field(value, WHAT, "up")?,
    })
}

/// The plain-data `Camera3D.mappedPose` record for a pose.
pub fn mapped_pose_value(pose: crate::MappedTrackingPose) -> functor_lang::Value {
    let point = |p: [f32; 3]| {
        record([
            ("x", functor_lang::Value::Number(p[0] as f64)),
            ("y", functor_lang::Value::Number(p[1] as f64)),
            ("z", functor_lang::Value::Number(p[2] as f64)),
        ])
    };
    record([
        ("position", point(pose.position)),
        ("forward", point(pose.forward)),
        ("up", point(pose.up)),
    ])
}

fn controller_value(controller: &XrControllerSnapshot) -> functor_lang::Value {
    record([
        ("active", functor_lang::Value::Bool(controller.active)),
        (
            "grip",
            option_value(controller.grip.map(tracking_pose_value)),
        ),
        ("aim", option_value(controller.aim.map(tracking_pose_value))),
        (
            "trigger",
            functor_lang::Value::Number(controller.trigger as f64),
        ),
        (
            "squeeze",
            functor_lang::Value::Number(controller.squeeze as f64),
        ),
        ("thumbstick", axes2_value(controller.thumbstick)),
        (
            "primaryPressed",
            functor_lang::Value::Bool(controller.primary_pressed),
        ),
        (
            "secondaryPressed",
            functor_lang::Value::Bool(controller.secondary_pressed),
        ),
        (
            "thumbstickPressed",
            functor_lang::Value::Bool(controller.thumbstick_pressed),
        ),
        (
            "menuPressed",
            functor_lang::Value::Bool(controller.menu_pressed),
        ),
    ])
}

/// Convert a 2-axis pair into the plain-data `Input.point2` record.
fn axes2_value(axes: [f32; 2]) -> functor_lang::Value {
    record([
        ("x", functor_lang::Value::Number(axes[0] as f64)),
        ("y", functor_lang::Value::Number(axes[1] as f64)),
    ])
}

fn gamepad_value(pad: &GamepadSnapshot) -> functor_lang::Value {
    record([
        ("leftStick", axes2_value(pad.left_stick)),
        ("rightStick", axes2_value(pad.right_stick)),
        (
            "leftTrigger",
            functor_lang::Value::Number(pad.left_trigger as f64),
        ),
        (
            "rightTrigger",
            functor_lang::Value::Number(pad.right_trigger as f64),
        ),
        ("south", functor_lang::Value::Bool(pad.south)),
        ("east", functor_lang::Value::Bool(pad.east)),
        ("west", functor_lang::Value::Bool(pad.west)),
        ("north", functor_lang::Value::Bool(pad.north)),
        ("leftBumper", functor_lang::Value::Bool(pad.left_bumper)),
        ("rightBumper", functor_lang::Value::Bool(pad.right_bumper)),
        (
            "leftStickPressed",
            functor_lang::Value::Bool(pad.left_stick_pressed),
        ),
        (
            "rightStickPressed",
            functor_lang::Value::Bool(pad.right_stick_pressed),
        ),
        ("dpadUp", functor_lang::Value::Bool(pad.dpad_up)),
        ("dpadDown", functor_lang::Value::Bool(pad.dpad_down)),
        ("dpadLeft", functor_lang::Value::Bool(pad.dpad_left)),
        ("dpadRight", functor_lang::Value::Bool(pad.dpad_right)),
        ("start", functor_lang::Value::Bool(pad.start)),
        ("select", functor_lang::Value::Bool(pad.select)),
    ])
}

fn touch_value(touch: &TouchSnapshot) -> functor_lang::Value {
    let points = |points: &[TouchPoint]| {
        functor_lang::Value::List(std::rc::Rc::new(
            points
                .iter()
                .map(|point| {
                    record([
                        ("id", functor_lang::Value::Number(point.id as f64)),
                        ("x", functor_lang::Value::Number(point.x as f64)),
                        ("y", functor_lang::Value::Number(point.y as f64)),
                    ])
                })
                .collect(),
        ))
    };
    record([
        ("touches", points(&touch.touches)),
        ("pressed", points(&touch.pressed)),
        ("released", points(&touch.released)),
    ])
}

/// Convert the shared shell snapshot into the typed, plain-data
/// `Input.snapshot` record delivered to a Functor Lang game's optional
/// `sampledInput` hook.
pub fn input_snapshot_value(snapshot: &InputSnapshot) -> functor_lang::Value {
    let key_values = |keys: &[Key]| {
        functor_lang::Value::List(std::rc::Rc::new(
            keys.iter()
                .filter_map(|key| key_input_value(*key as i32))
                .collect(),
        ))
    };
    let mouse_buttons_value = |buttons: MouseButtons| {
        record([
            ("left", functor_lang::Value::Bool(buttons.left)),
            ("right", functor_lang::Value::Bool(buttons.right)),
            ("middle", functor_lang::Value::Bool(buttons.middle)),
        ])
    };
    let xr = snapshot.xr.as_ref().map(|xr| {
        record([
            ("body", option_value(xr.body.as_deref().map(XrBodySnapshot::value))),
            ("head", option_value(xr.head.map(tracking_pose_value))),
            ("left", controller_value(&xr.left)),
            ("right", controller_value(&xr.right)),
        ])
    });
    record([
        ("heldKeys", key_values(&snapshot.held_keys)),
        ("pressedKeys", key_values(&snapshot.pressed_keys)),
        ("releasedKeys", key_values(&snapshot.released_keys)),
        (
            "mouse",
            record([
                ("x", functor_lang::Value::Number(snapshot.mouse.x as f64)),
                ("y", functor_lang::Value::Number(snapshot.mouse.y as f64)),
                (
                    "surfaceWidth",
                    functor_lang::Value::Number(snapshot.mouse.surface_width as f64),
                ),
                (
                    "surfaceHeight",
                    functor_lang::Value::Number(snapshot.mouse.surface_height as f64),
                ),
                ("buttons", mouse_buttons_value(snapshot.mouse.buttons)),
                ("pressed", mouse_buttons_value(snapshot.mouse.pressed)),
                ("released", mouse_buttons_value(snapshot.mouse.released)),
            ]),
        ),
        ("xr", option_value(xr)),
        (
            "gamepad",
            option_value(snapshot.gamepad.as_ref().map(gamepad_value)),
        ),
        (
            "touch",
            option_value(snapshot.touch.as_ref().map(touch_value)),
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::{
        apply_key_transition_to_snapshot, apply_mouse_transition_to_snapshot,
        apply_touch_transition, input_snapshot_value, mouse_button_input_value,
        tracking_pose_from_value, tracking_pose_value, GamepadSnapshot, InputEdges, InputSnapshot,
        Key, MouseButton, MouseButtons, MouseSnapshot, RecordedInput, TouchPhase, TouchPoint,
        TouchSnapshot, XrControllerSnapshot, XrInputSnapshot,
    };
    use crate::TrackingPose;

    #[test]
    fn names_are_canonical() {
        assert_eq!(Key::W.name(), "W");
        assert_eq!(Key::Up.name(), "Up");
        assert_eq!(Key::Space.name(), "Space");
        // Digits are bare — the name a game's `input` hook matches on.
        assert_eq!(Key::Num0.name(), "0");
        assert_eq!(Key::Num9.name(), "9");
    }

    #[test]
    fn ctor_tags_are_canonical() {
        assert_eq!(Key::W.ctor_tag().as_deref(), Some("Key.W"));
        assert_eq!(Key::Up.ctor_tag().as_deref(), Some("Key.Up"));
        // Digits keep the identifier spelling (ctor names can't be bare digits).
        assert_eq!(Key::Num0.ctor_tag().as_deref(), Some("Key.Num0"));
        // Unknown is filtered before dispatch — no constructor exists for it.
        assert_eq!(Key::Unknown.ctor_tag(), None);
        // Every deliverable key has a tag.
        for key in Key::ALL.into_iter().skip(1) {
            assert!(key.ctor_tag().is_some());
        }
    }

    /// Drift guard: every deliverable `Key` maps to a constructor the
    /// built-in `Key` module actually declares, and the module declares
    /// nothing else — this enum and `KEY_MODULE_SRC` (functor_lang::project)
    /// must move together.
    #[test]
    fn ctor_tags_cover_the_module() {
        let project = functor_lang::project::load_single_source("game", "let x = 0.0\n")
            .unwrap_or_else(|e| panic!("empty project loads: {}", e.render()));
        let key_ty = project
            .module
            .types
            .iter()
            .find(|t| t.name == "Key.t")
            .expect("the built-in Key module is injected");
        let declared: std::collections::BTreeSet<String> = match &key_ty.body {
            functor_lang::ast::TypeBody::Variants(variants) => {
                variants.iter().map(|v| v.name.clone()).collect()
            }
            _ => panic!("Key.t must be a variant type"),
        };
        let expected: std::collections::BTreeSet<String> =
            Key::ALL.into_iter().filter_map(|k| k.ctor_tag()).collect();
        assert_eq!(declared, expected, "Key enum and KEY_MODULE_SRC drifted");
    }

    /// The mouse twin of `ctor_tags_cover_the_module`: every deliverable
    /// `MouseButton` maps to a constructor the built-in `Mouse` module
    /// declares, and it declares nothing else.
    #[test]
    fn mouse_ctor_tags_cover_the_module() {
        let project = functor_lang::project::load_single_source("game", "let x = 0.0\n")
            .unwrap_or_else(|e| panic!("empty project loads: {}", e.render()));
        let mouse_ty = project
            .module
            .types
            .iter()
            .find(|t| t.name == "Mouse.t")
            .expect("the built-in Mouse module is injected");
        let declared: std::collections::BTreeSet<String> = match &mouse_ty.body {
            functor_lang::ast::TypeBody::Variants(variants) => {
                variants.iter().map(|v| v.name.clone()).collect()
            }
            _ => panic!("Mouse.t must be a variant type"),
        };
        let expected: std::collections::BTreeSet<String> = MouseButton::ALL
            .into_iter()
            .filter_map(|b| b.ctor_tag())
            .collect();
        assert_eq!(
            declared, expected,
            "MouseButton enum and MOUSE_MODULE_SRC drifted"
        );
    }

    #[test]
    fn mouse_button_from_i32_round_trips() {
        for (i, button) in MouseButton::ALL.iter().enumerate() {
            assert_eq!(
                *button as i32, i as i32,
                "MouseButton::ALL must be contiguous from 0"
            );
            assert_eq!(MouseButton::from_i32(*button as i32), Some(*button));
        }
        assert_eq!(MouseButton::from_i32(MouseButton::ALL.len() as i32), None);
        assert_eq!(MouseButton::from_i32(-1), None);
    }

    #[test]
    fn mouse_button_names_and_wire_spellings_are_canonical() {
        assert_eq!(MouseButton::Left.name(), "Left");
        assert_eq!(MouseButton::Left.ctor_tag().as_deref(), Some("Mouse.Left"));
        assert_eq!(MouseButton::Unknown.ctor_tag(), None);
        assert_eq!(MouseButton::from_name("left"), Some(MouseButton::Left));
        assert_eq!(MouseButton::from_name("Right"), Some(MouseButton::Right));
        assert_eq!(MouseButton::from_name("MIDDLE"), Some(MouseButton::Middle));
        assert_eq!(MouseButton::from_name("thumb"), None);
        // Unknown is never delivered as a variant.
        assert!(mouse_button_input_value(MouseButton::Unknown as i32).is_none());
        assert_eq!(
            mouse_button_input_value(MouseButton::Right as i32)
                .unwrap()
                .to_string(),
            "Mouse.Right"
        );
    }

    #[test]
    fn held_buttons_fold_edges_and_ignore_unknown() {
        let mut buttons = MouseButtons::default();
        buttons.set(MouseButton::Left, true);
        buttons.set(MouseButton::Middle, true);
        assert!(buttons.is_down(MouseButton::Left));
        assert!(buttons.is_down(MouseButton::Middle));
        assert!(!buttons.is_down(MouseButton::Right));
        buttons.set(MouseButton::Left, false);
        assert!(!buttons.is_down(MouseButton::Left));
        // An unmodeled platform button cannot corrupt the held set.
        let before = buttons;
        buttons.set(MouseButton::Unknown, true);
        assert_eq!(buttons, before);
        assert!(!buttons.is_down(MouseButton::Unknown));
    }

    #[test]
    fn from_i32_round_trips() {
        for (i, key) in Key::ALL.iter().enumerate() {
            // Prove ALL is contiguous from 0 (not just that round-trips work) —
            // otherwise the length-as-ceiling check below wouldn't be sound, and
            // a gap could hide a missing variant.
            assert_eq!(*key as i32, i as i32, "Key::ALL must be contiguous from 0");
            assert_eq!(Key::from_i32(*key as i32), Some(*key));
        }
        assert_eq!(Key::from_i32(Key::ALL.len() as i32), None);
        assert_eq!(Key::from_i32(-1), None);
    }

    #[test]
    fn from_name_accepts_the_shared_debug_wire_spellings() {
        assert_eq!(Key::from_name("w"), Some(Key::W));
        assert_eq!(Key::from_name("W"), Some(Key::W));
        assert_eq!(Key::from_name("Up"), Some(Key::Up));
        assert_eq!(Key::from_name("SPACE"), Some(Key::Space));
        assert_eq!(Key::from_name("0"), Some(Key::Num0));
        assert_eq!(Key::from_name("9"), Some(Key::Num9));
        assert_eq!(Key::from_name("Tab"), Some(Key::Tab));
        assert_eq!(Key::from_name("f12"), Some(Key::F12));
        assert_eq!(Key::from_name("leftbracket"), Some(Key::LeftBracket));
        // Every deliverable key parses by its variant's name.
        for key in Key::ALL.into_iter().skip(1) {
            assert_eq!(Key::from_name(&format!("{key:?}")), Some(key), "{key:?}");
        }
        assert_eq!(Key::from_name("unknown"), None);
        assert_eq!(Key::from_name(""), None);
    }

    #[test]
    fn dense_snapshot_payload_does_not_inflate_sparse_recorded_events() {
        assert!(
            std::mem::size_of::<RecordedInput>() <= 64,
            "RecordedInput is {} bytes; keep the snapshot payload indirect",
            std::mem::size_of::<RecordedInput>()
        );
    }

    #[test]
    fn input_snapshot_omits_absent_xr_and_round_trips_present_xr() {
        let desktop = InputSnapshot {
            held_keys: vec![Key::W],
            mouse: MouseSnapshot {
                x: 10,
                y: 20,
                surface_width: 800,
                surface_height: 600,
                ..Default::default()
            },
            xr: None,
            ..InputSnapshot::default()
        };
        let desktop_json = serde_json::to_value(&desktop).unwrap();
        assert_eq!(
            desktop_json,
            serde_json::json!({
                "held_keys": ["W"],
                "pressed_keys": [],
                "released_keys": [],
                "mouse": {
                    "x": 10,
                    "y": 20,
                    "surface_width": 800,
                    "surface_height": 600,
                    "buttons": { "left": false, "right": false, "middle": false },
                    "pressed": { "left": false, "right": false, "middle": false },
                    "released": { "left": false, "right": false, "middle": false }
                }
            })
        );
        // Newer mouse fields and edge sets are defaulted on the wire, so a
        // capture taken before they existed (and a hand-written injection)
        // still decodes.
        let legacy: InputSnapshot = serde_json::from_value(
            serde_json::json!({ "held_keys": [], "mouse": { "x": 1, "y": 2 } }),
        )
        .unwrap();
        assert_eq!(legacy.mouse.buttons, MouseButtons::default());
        assert_eq!(legacy.mouse.surface_width, 0);
        assert_eq!(legacy.mouse.surface_height, 0);
        assert!(legacy.pressed_keys.is_empty());
        assert!(legacy.released_keys.is_empty());
        assert_eq!(legacy.mouse.pressed, MouseButtons::default());
        assert_eq!(legacy.mouse.released, MouseButtons::default());

        let xr = InputSnapshot {
            xr: Some(XrInputSnapshot {
                body: None,
                head: Some(TrackingPose::IDENTITY),
                left: XrControllerSnapshot {
                    active: true,
                    trigger: 0.75,
                    thumbstick: [-0.25, 1.0],
                    primary_pressed: true,
                    ..XrControllerSnapshot::default()
                },
                right: XrControllerSnapshot::default(),
            }),
            ..InputSnapshot::default()
        };
        let encoded = serde_json::to_string(&xr).unwrap();
        assert_eq!(serde_json::from_str::<InputSnapshot>(&encoded).unwrap(), xr);

        // The gamepad and touch domains follow the same wire contract:
        // omitted when absent (asserted by the exact desktop JSON above),
        // round-tripped when present.
        let devices = InputSnapshot {
            gamepad: Some(GamepadSnapshot {
                left_stick: [0.5, -0.5],
                left_trigger: 1.0,
                south: true,
                select: true,
                ..GamepadSnapshot::default()
            }),
            touch: Some(TouchSnapshot {
                touches: vec![TouchPoint {
                    id: 2,
                    x: 10.5,
                    y: 20.0,
                }],
                pressed: vec![],
                released: vec![TouchPoint {
                    id: 0,
                    x: 1.0,
                    y: 2.0,
                }],
            }),
            ..InputSnapshot::default()
        };
        let encoded = serde_json::to_string(&devices).unwrap();
        assert_eq!(
            serde_json::from_str::<InputSnapshot>(&encoded).unwrap(),
            devices
        );
    }

    #[test]
    fn functor_value_preserves_the_typed_snapshot_shape() {
        let snapshot = InputSnapshot {
            held_keys: vec![Key::W, Key::Space],
            pressed_keys: vec![Key::Space],
            released_keys: vec![Key::Enter],
            mouse: MouseSnapshot {
                x: 12,
                y: -4,
                surface_width: 1440,
                surface_height: 900,
                buttons: MouseButtons {
                    left: true,
                    right: false,
                    middle: false,
                },
                pressed: MouseButtons {
                    left: true,
                    ..MouseButtons::default()
                },
                released: MouseButtons {
                    right: true,
                    ..MouseButtons::default()
                },
            },
            xr: Some(XrInputSnapshot {
                body: None,
                head: Some(TrackingPose::IDENTITY),
                left: XrControllerSnapshot::default(),
                right: XrControllerSnapshot {
                    active: true,
                    aim: Some(TrackingPose::new([0.25, -0.5, -1.0], [0.0, 0.0, 0.0, 1.0])),
                    trigger: 0.75,
                    primary_pressed: true,
                    ..XrControllerSnapshot::default()
                },
            }),
            gamepad: Some(GamepadSnapshot {
                left_stick: [-0.5, 1.0],
                right_trigger: 0.25,
                south: true,
                dpad_left: true,
                ..GamepadSnapshot::default()
            }),
            touch: Some(TouchSnapshot {
                touches: vec![TouchPoint {
                    id: 0,
                    x: 120.0,
                    y: 48.5,
                }],
                pressed: vec![TouchPoint {
                    id: 0,
                    x: 118.0,
                    y: 50.0,
                }],
                released: vec![TouchPoint {
                    id: 1,
                    x: 300.0,
                    y: 200.0,
                }],
            }),
        };
        let rendered = input_snapshot_value(&snapshot).to_string();
        assert!(
            rendered.contains("heldKeys: [Key.W, Key.Space]"),
            "{rendered}"
        );
        assert!(rendered.contains("pressedKeys: [Key.Space]"), "{rendered}");
        assert!(rendered.contains("releasedKeys: [Key.Enter]"), "{rendered}");
        assert!(
            rendered.contains("surfaceWidth: 1440") && rendered.contains("surfaceHeight: 900"),
            "{rendered}"
        );
        assert!(
            rendered.contains(
                "buttons: { left: true, right: false, middle: false }, pressed: { left: true, right: false, middle: false }, released: { left: false, right: true, middle: false }"
            ),
            "{rendered}"
        );
        assert!(rendered.contains("xr: Option.Some("), "{rendered}");
        assert!(rendered.contains("trigger: 0.75"), "{rendered}");
        assert!(rendered.contains("primaryPressed: true"), "{rendered}");
        assert!(rendered.contains("gamepad: Option.Some("), "{rendered}");
        assert!(
            rendered.contains("leftStick: { x: -0.5, y: 1 }"),
            "{rendered}"
        );
        assert!(rendered.contains("rightTrigger: 0.25"), "{rendered}");
        assert!(rendered.contains("south: true"), "{rendered}");
        assert!(rendered.contains("dpadLeft: true"), "{rendered}");
        assert!(rendered.contains("select: false"), "{rendered}");

        assert!(rendered.contains("touch: Option.Some("), "{rendered}");
        assert!(
            rendered.contains("touches: [{ id: 0, x: 120, y: 48.5 }]"),
            "{rendered}"
        );
        assert!(
            rendered.contains("pressed: [{ id: 0, x: 118, y: 50 }]"),
            "{rendered}"
        );
        assert!(
            rendered.contains("released: [{ id: 1, x: 300, y: 200 }]"),
            "{rendered}"
        );

        // Without a device the domains are explicit None, never zeroed records.
        let bare = input_snapshot_value(&InputSnapshot::default()).to_string();
        assert!(bare.contains("gamepad: Option.None"), "{bare}");
        assert!(bare.contains("touch: Option.None"), "{bare}");
    }

    #[test]
    fn touch_phase_from_i32_round_trips() {
        // The numeric encoding page input bridges use — pinned so reordering
        // the enum cannot silently remap a bridge.
        assert_eq!(TouchPhase::from_i32(0), Some(TouchPhase::Begin));
        assert_eq!(TouchPhase::from_i32(1), Some(TouchPhase::Move));
        assert_eq!(TouchPhase::from_i32(2), Some(TouchPhase::End));
        assert_eq!(TouchPhase::from_i32(3), Some(TouchPhase::Cancel));
        assert_eq!(TouchPhase::from_i32(4), None);
        assert_eq!(TouchPhase::from_i32(-1), None);
    }

    #[test]
    fn touch_recovery_clears_levels_without_model_visible_edges() {
        // The key/mouse recovery contract: a release folded with
        // `record_edge: false` unsticks the physical level while inventing no
        // edge the game never received.
        let mut touch: Option<TouchSnapshot> = None;
        let mut edges = InputEdges::default();
        let point = TouchPoint {
            id: 0,
            x: 5.0,
            y: 5.0,
        };
        apply_touch_transition(&mut touch, &mut edges, TouchPhase::Begin, point, true);
        edges.clear();
        assert!(apply_touch_transition(
            &mut touch,
            &mut edges,
            TouchPhase::Cancel,
            point,
            false,
        ));
        assert!(touch.as_ref().unwrap().touches.is_empty());
        let mut snapshot = InputSnapshot::default();
        edges.apply_to(&mut snapshot);
        assert!(snapshot.touch.is_none(), "no edges → no materialization");
    }

    #[test]
    fn touch_transitions_fold_like_keyboard_edges() {
        let mut touch: Option<TouchSnapshot> = None;
        let mut edges = InputEdges::default();
        let point = |id, x, y| TouchPoint { id, x, y };

        // Begin materializes the domain, records a press, and holds the level.
        assert!(apply_touch_transition(
            &mut touch,
            &mut edges,
            TouchPhase::Begin,
            point(0, 10.0, 20.0),
            true,
        ));
        // Move repositions the level without a new edge; moving an unknown
        // contact is a no-op.
        assert!(apply_touch_transition(
            &mut touch,
            &mut edges,
            TouchPhase::Move,
            point(0, 15.0, 25.0),
            true,
        ));
        assert!(!apply_touch_transition(
            &mut touch,
            &mut edges,
            TouchPhase::Move,
            point(7, 0.0, 0.0),
            true,
        ));
        // A second contact, then a quick tap of it before the step: both its
        // edges survive while the level is already gone.
        assert!(apply_touch_transition(
            &mut touch,
            &mut edges,
            TouchPhase::Begin,
            point(1, 100.0, 100.0),
            true,
        ));
        assert!(apply_touch_transition(
            &mut touch,
            &mut edges,
            TouchPhase::End,
            point(1, 101.0, 99.0),
            true,
        ));

        let mut snapshot = InputSnapshot {
            touch: touch.clone(),
            ..InputSnapshot::default()
        };
        edges.apply_to(&mut snapshot);
        let sampled = snapshot.touch.as_ref().unwrap();
        assert_eq!(sampled.touches, vec![point(0, 15.0, 25.0)]);
        assert_eq!(
            sampled.pressed,
            vec![point(0, 10.0, 20.0), point(1, 100.0, 100.0)]
        );
        assert_eq!(sampled.released, vec![point(1, 101.0, 99.0)]);

        // Consumed edges clear from both accumulator and snapshot; levels stay.
        edges.clear();
        snapshot.clear_edges();
        let sampled = snapshot.touch.as_ref().unwrap();
        assert!(sampled.pressed.is_empty() && sampled.released.is_empty());
        assert_eq!(sampled.touches, vec![point(0, 15.0, 25.0)]);

        // Cancel reports through released — a stolen gesture never leaks a
        // held contact. There is deliberately no silent-recovery mode: every
        // touch removal is model-visible.
        assert!(apply_touch_transition(
            &mut touch,
            &mut edges,
            TouchPhase::Cancel,
            point(0, 15.0, 25.0),
            true,
        ));
        let mut cancelled = InputSnapshot {
            touch: touch.clone(),
            ..InputSnapshot::default()
        };
        edges.apply_to(&mut cancelled);
        let sampled = cancelled.touch.as_ref().unwrap();
        assert!(sampled.touches.is_empty());
        assert_eq!(sampled.released, vec![point(0, 15.0, 25.0)]);
        // Ending an already-gone contact is a no-op.
        assert!(!apply_touch_transition(
            &mut touch,
            &mut edges,
            TouchPhase::End,
            point(0, 15.0, 25.0),
            true,
        ));

        // A Begin on an id already held means an End was lost (ids are
        // reused ordinals): the reducer records an implicit release at the
        // STALE position plus a fresh press, so neither contact is swallowed.
        let mut edges = InputEdges::default();
        let mut reused: Option<TouchSnapshot> = None;
        apply_touch_transition(
            &mut reused,
            &mut edges,
            TouchPhase::Begin,
            point(0, 10.0, 10.0),
            true,
        );
        edges.clear();
        apply_touch_transition(
            &mut reused,
            &mut edges,
            TouchPhase::Begin,
            point(0, 90.0, 90.0),
            true,
        );
        let mut relanded = InputSnapshot::default();
        edges.apply_to(&mut relanded);
        let sampled = relanded.touch.as_ref().unwrap();
        assert_eq!(sampled.released, vec![point(0, 10.0, 10.0)]);
        assert_eq!(sampled.pressed, vec![point(0, 90.0, 90.0)]);
        assert_eq!(
            reused.as_ref().unwrap().touches,
            vec![point(0, 90.0, 90.0)]
        );

        // A tap landing entirely between steps still reaches the game even
        // when no level state existed: pending edges materialize the domain.
        let mut edges = InputEdges::default();
        let mut fresh: Option<TouchSnapshot> = None;
        apply_touch_transition(
            &mut fresh,
            &mut edges,
            TouchPhase::Begin,
            point(3, 5.0, 5.0),
            true,
        );
        apply_touch_transition(
            &mut fresh,
            &mut edges,
            TouchPhase::End,
            point(3, 5.0, 5.0),
            true,
        );
        let mut bare = InputSnapshot::default();
        edges.apply_to(&mut bare);
        let sampled = bare.touch.as_ref().unwrap();
        assert!(sampled.touches.is_empty());
        assert_eq!(sampled.pressed, vec![point(3, 5.0, 5.0)]);
        assert_eq!(sampled.released, vec![point(3, 5.0, 5.0)]);
    }

    /// The mapping tables' ONLY failure mode is a wrong index, so each entry
    /// is checked one-hot: exactly the expected field lights up, every other
    /// field stays false — a transposition anywhere fails.
    fn assert_one_hot(pad: &GamepadSnapshot, lit: Option<usize>, source: &str) {
        let fields: [(&str, bool); 14] = [
            ("south", pad.south),
            ("east", pad.east),
            ("west", pad.west),
            ("north", pad.north),
            ("left_bumper", pad.left_bumper),
            ("right_bumper", pad.right_bumper),
            ("select", pad.select),
            ("start", pad.start),
            ("left_stick_pressed", pad.left_stick_pressed),
            ("right_stick_pressed", pad.right_stick_pressed),
            ("dpad_up", pad.dpad_up),
            ("dpad_down", pad.dpad_down),
            ("dpad_left", pad.dpad_left),
            ("dpad_right", pad.dpad_right),
        ];
        for (index, (name, value)) in fields.iter().enumerate() {
            assert_eq!(
                *value,
                lit == Some(index),
                "{source}: field `{name}` wrong"
            );
        }
    }

    #[test]
    fn standard_mapping_converts_axes_triggers_and_every_button_index() {
        // Field order of `assert_one_hot` for each standard button index;
        // None = no snapshot field (trigger shadows 6/7, guide 16).
        let expected: [Option<usize>; 16] = [
            Some(0),  // 0 south
            Some(1),  // 1 east
            Some(2),  // 2 west
            Some(3),  // 3 north
            Some(4),  // 4 left bumper
            Some(5),  // 5 right bumper
            None,     // 6 left trigger's digital shadow
            None,     // 7 right trigger's digital shadow
            Some(6),  // 8 select
            Some(7),  // 9 start
            Some(8),  // 10 left stick click
            Some(9),  // 11 right stick click
            Some(10), // 12 dpad up
            Some(11), // 13 dpad down
            Some(12), // 14 dpad left
            Some(13), // 15 dpad right
        ];
        for (index, lit) in expected.into_iter().enumerate() {
            let mut buttons = [false; 16];
            buttons[index] = true;
            let pad = GamepadSnapshot::from_standard_mapping([0.0; 4], [0.0; 2], buttons);
            assert_one_hot(&pad, lit, &format!("standard button {index}"));
        }

        // Browser Y is down-positive: stick pushed UP reads negative.
        let pad = GamepadSnapshot::from_standard_mapping(
            [0.25, -1.0, -0.5, 1.0],
            [0.75, 0.0],
            [false; 16],
        );
        assert_eq!(pad.left_stick, [0.25, 1.0]);
        assert_eq!(pad.right_stick, [-0.5, -1.0]);
        assert_eq!(pad.left_trigger, 0.75);
        assert_eq!(pad.right_trigger, 0.0);

        // Out-of-range values clamp, and NaN (a duck-typed pad missing a
        // numeric value) reads as rest instead of poisoning the model.
        let wild = GamepadSnapshot::from_standard_mapping(
            [2.0, 2.0, f32::NAN, f32::NAN],
            [3.0, f32::NAN],
            [false; 16],
        );
        assert_eq!(wild.left_stick, [1.0, -1.0]);
        assert_eq!(wild.right_stick, [0.0, 0.0]);
        assert_eq!(wild.left_trigger, 1.0);
        assert_eq!(wild.right_trigger, 0.0);
    }

    #[test]
    fn glfw_mapping_converts_axes_triggers_and_every_button_index() {
        let expected: [Option<usize>; 15] = [
            Some(0),  // 0 A → south
            Some(1),  // 1 B → east
            Some(2),  // 2 X → west
            Some(3),  // 3 Y → north
            Some(4),  // 4 left bumper
            Some(5),  // 5 right bumper
            Some(6),  // 6 back → select
            Some(7),  // 7 start
            None,     // 8 guide (dropped)
            Some(8),  // 9 left thumb
            Some(9),  // 10 right thumb
            Some(10), // 11 dpad up
            Some(13), // 12 dpad RIGHT (GLFW order differs from standard)
            Some(11), // 13 dpad down
            Some(12), // 14 dpad left
        ];
        for (index, lit) in expected.into_iter().enumerate() {
            let mut buttons = [false; 15];
            buttons[index] = true;
            let pad = GamepadSnapshot::from_glfw_mapping([0.0; 6], buttons);
            assert_one_hot(&pad, lit, &format!("glfw button {index}"));
        }

        // GLFW: stick pushed UP reads negative Y; triggers rest at -1.0.
        let pad = GamepadSnapshot::from_glfw_mapping([0.25, -1.0, -0.5, 1.0, -1.0, 1.0], [false; 15]);
        assert_eq!(pad.left_stick, [0.25, 1.0]);
        assert_eq!(pad.right_stick, [-0.5, -1.0]);
        assert_eq!(pad.left_trigger, 0.0);
        assert_eq!(pad.right_trigger, 1.0);

        // An exact 0.0 is an UNMAPPED trigger axis (GLFW zero-initializes and
        // only writes mapped axes) and must read as rest — midpoint
        // normalization would report it permanently half-pulled. A REAL
        // near-center trigger still normalizes continuously.
        assert_eq!(
            GamepadSnapshot::from_glfw_mapping([0.0; 6], [false; 15]).left_trigger,
            0.0
        );
        let near = GamepadSnapshot::from_glfw_mapping(
            [0.0, 0.0, 0.0, 0.0, 0.001, -0.001],
            [false; 15],
        );
        assert!((near.left_trigger - 0.5005).abs() < 1e-4);
        assert!((near.right_trigger - 0.4995).abs() < 1e-4);

        // Clamps and NaN guards, as with the standard mapping.
        let wild = GamepadSnapshot::from_glfw_mapping(
            [2.0, 2.0, f32::NAN, f32::NAN, 3.0, f32::NAN],
            [false; 15],
        );
        assert_eq!(wild.left_stick, [1.0, -1.0]);
        assert_eq!(wild.right_stick, [0.0, 0.0]);
        assert_eq!(wild.left_trigger, 1.0);
        assert_eq!(wild.right_trigger, 0.0);
    }

    #[test]
    fn tracking_pose_functor_value_round_trips() {
        let pose = TrackingPose::new([1.0, -2.0, 3.5], [0.1, 0.2, 0.3, 0.9]);
        assert_eq!(
            tracking_pose_from_value(&tracking_pose_value(pose)).unwrap(),
            pose
        );
    }

    #[test]
    fn snapshot_transition_reducer_handles_repeat_quick_tap_and_recovery() {
        let mut snapshot = InputSnapshot::default();
        let mut edges = InputEdges::default();

        assert!(apply_key_transition_to_snapshot(
            &mut snapshot,
            &mut edges,
            Key::Space,
            true,
            true,
        ));
        assert!(!apply_key_transition_to_snapshot(
            &mut snapshot,
            &mut edges,
            Key::Space,
            true,
            true,
        ));
        assert!(apply_key_transition_to_snapshot(
            &mut snapshot,
            &mut edges,
            Key::Space,
            false,
            true,
        ));
        assert!(apply_mouse_transition_to_snapshot(
            &mut snapshot,
            &mut edges,
            MouseButton::Left,
            true,
            true,
        ));
        assert!(apply_mouse_transition_to_snapshot(
            &mut snapshot,
            &mut edges,
            MouseButton::Left,
            false,
            true,
        ));

        edges.apply_to(&mut snapshot);
        assert!(snapshot.held_keys.is_empty());
        assert_eq!(snapshot.pressed_keys, vec![Key::Space]);
        assert_eq!(snapshot.released_keys, vec![Key::Space]);
        assert!(!snapshot.mouse.buttons.left);
        assert!(snapshot.mouse.pressed.left);
        assert!(snapshot.mouse.released.left);

        // Recovery-only releases fix final physical levels without creating
        // model-visible sampled edges.
        snapshot.clear_edges();
        edges.clear();
        snapshot.held_keys.push(Key::Enter);
        snapshot.mouse.buttons.right = true;
        assert!(apply_key_transition_to_snapshot(
            &mut snapshot,
            &mut edges,
            Key::Enter,
            false,
            false,
        ));
        assert!(apply_mouse_transition_to_snapshot(
            &mut snapshot,
            &mut edges,
            MouseButton::Right,
            false,
            false,
        ));
        edges.apply_to(&mut snapshot);
        assert!(snapshot.held_keys.is_empty());
        assert!(!snapshot.mouse.buttons.right);
        assert!(snapshot.released_keys.is_empty());
        assert_eq!(snapshot.mouse.released, MouseButtons::default());

        // Once physical recovery removed the stale level, a fresh press is a
        // real edge again.
        assert!(apply_key_transition_to_snapshot(
            &mut snapshot,
            &mut edges,
            Key::Enter,
            true,
            true,
        ));
        edges.apply_to(&mut snapshot);
        assert_eq!(snapshot.held_keys, vec![Key::Enter]);
        assert_eq!(snapshot.pressed_keys, vec![Key::Enter]);
    }
}
