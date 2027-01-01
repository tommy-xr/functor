//! Random play-testing ([`functor_runtime_common::play_test`], `functor test
//! --play`) over small games.

use std::sync::Arc;

use functor_runtime_common::functor_lang_producer::EntryRole;
use functor_runtime_common::play_test::{
    picture, play, search, shrink, Act, Answer, ConnectionTiming, Failure, Fault, Found, Game, HostFaults, Input, Kind, LatePreload, Replay, STEPS,
};
use functor_runtime_common::storage::{set_project_reader, ProjectReadError, ProjectReader};
use functor_runtime_common::{Key, MouseButton};

const DRAW: &str = "\nlet draw = (model, tts) => Frame.create2D(Camera2D.create(20.0, 12.0), \
Sprite.circle(Color.rgb(1.0, 0.4, 0.7), 1.0))\n";

/// One test plays at a time: the outbound queues are process-wide (which is
/// why these are not unit tests, beside others that use them).
static PLAYING: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn load(source: &str) -> Game {
    let source = if source.contains("let draw") { source.to_string() } else { format!("{source}{DRAW}") };
    Game::load(vec![("game.fun".to_string(), source)], EntryRole::Prefix(String::new())).expect("loads")
}

fn find(source: &str, games: u64) -> (Game, Option<Found>) {
    let _playing = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
    let game = load(source);
    let found = search(&game, games).expect("plays");
    let found = found.map(|found| shrink(&game, found));
    // The input and faults reported are the ones that fail.
    if let Some(Found {
        game: seed,
        failure,
        acts,
        faults,
    }) = &found
    {
        let again = play(&game, *seed, acts, faults, failure.host, failure.step)
            .expect("replays")
            .expect("fails again");
        assert_eq!(
            (again.step, &again.kind),
            (failure.step, &failure.kind),
            "{acts:?} {faults:?}"
        );
    }
    (game, found)
}

fn input(found: &Found) -> Vec<String> {
    found.acts.iter().map(Act::to_string).collect()
}

#[test]
fn a_broken_invariant_shrinks_to_the_keys_that_break_it() {
    let source = "let init = { armed: false, shots: 0.0 }
let input = (m, key, isDown) =>
  if not isDown then m else
  match key with
  | Key.A => { m with armed: true }
  | Key.Space => if m.armed then { m with shots: m.shots + 1.0 } else m
  | Key.R => init
  | _ => m
let tick = (m, dt, tts) => m
let invariant = (m) => m.shots >= 0.0 && m.shots < 2.0";
    let (game, found) = find(source, 20);
    assert_eq!(game.keys, [Key::A, Key::R, Key::Space]);
    let found = found.expect("found");
    assert_eq!(
        found.failure.kind,
        Kind::Invariant("m.shots < 2.0".to_string())
    );
    assert!(
        found
            .failure
            .message
            .ends_with("false: m.shots < 2.0 (2 < 2)"),
        "{}",
        found.failure.message
    );
    let keys: Vec<Input> = found.acts.iter().map(|a| a.input).collect();
    let (a, space) = (Input::Key(Key::A), Input::Key(Key::Space));
    assert_eq!(keys, [a, space, space], "{:?}", input(&found));
    assert!(
        found.acts.iter().all(|act| act.hold == 1),
        "{:?}",
        input(&found)
    );
    // The two taps of Space need a release between them.
    assert!(found.failure.step <= 3, "{:?}", input(&found));
    // The same games every time.
    let again = find(source, 20).1.expect("found again");
    assert_eq!((again.game, again.acts), (found.game, found.acts));
}

/// Only a step's change breaks this one: no model does by itself.
#[test]
fn a_change_between_two_steps_can_break_the_invariant() {
    let source = "let init = { score: 0.0 }
let input = (m, key, isDown) =>
  if not isDown then m else
  match key with
  | Key.Space => { m with score: m.score + 1.0 }
  | Key.R => init
  | _ => m
let tick = (m, dt, tts) => m
let invariant = (before, after) => after.score >= before.score";
    let found = find(source, 20).1.expect("found");
    assert_eq!(
        found.failure.kind,
        Kind::Invariant("after.score >= before.score".to_string())
    );
    let keys: Vec<Input> = found.acts.iter().map(|a| a.input).collect();
    assert_eq!(keys, [Input::Key(Key::Space), Input::Key(Key::R)]);
    // `R` in the same step would undo the point before any step ended with it.
    assert!(found.acts[1].at > found.acts[0].at, "{:?}", found.acts);
}

#[test]
fn a_held_key_keeps_the_hold_it_needs() {
    let (_, found) = find(
        "let init = 0.0
let sampledInput = (m, i: Input.snapshot) =>
  if List.any((k) => k == Key.D, i.heldKeys) then m + 1.0 else 0.0
let tick = (m, dt, tts) => m
let invariant = (m) => m < 20.0",
        20,
    );
    assert_eq!(
        input(&found.expect("found")),
        ["step 1: hold D for 20 steps"]
    );
}

#[test]
fn a_runtime_error_is_a_failure_without_an_invariant() {
    let (game, found) = find(
        "let init = [1.0]
let mouseButton = (m, button, isDown) => if isDown then [] else m
let tick = (m, dt, tts) => match m with | [x] => m",
        20,
    );
    assert!(!game.has_invariant);
    assert_eq!(
        game.buttons,
        [MouseButton::Left, MouseButton::Right, MouseButton::Middle]
    );
    let found = found.expect("found");
    assert!(
        matches!(&found.failure.kind, Kind::Error { entry, at }
            if entry == "tick" && at.starts_with("game.fun:3:")),
        "{:?}",
        found.failure
    );
    assert_eq!(found.acts.len(), 1, "{:?}", input(&found));
}

#[test]
fn a_broken_contract_is_a_failure_at_its_clause() {
    let (_, found) = find(
        "let init = { hp: 2.0 }
let hurt = (m, by: float) ensures result.hp >= 0.0 => { m with hp: m.hp - by }
let input = (m, key, isDown) => if isDown && key == Key.Space then hurt(m, 1.0) else m
let tick = (m, dt, tts) => m",
        20,
    );
    let found = found.expect("found");
    assert!(
        matches!(&found.failure.kind, Kind::Error { entry, at }
            if entry == "input" && at == "game.fun:2:27"),
        "{:?}",
        found.failure
    );
    let said = "contract of `hurt` failed: `ensures result.hp >= 0.0` (-1 >= 0) \
— called with m = { hp: 0 }, by = 1 — returned { hp: -1 }";
    assert!(found.failure.message.ends_with(said), "{}", found.failure.message);
    assert_eq!(found.acts.len(), 3, "{:?}", input(&found));
}

#[test]
fn a_failure_no_input_causes_says_so() {
    let (_, found) = find(
        "let init = 0.0
let input = (m, key, isDown) => m
let tick = (m, dt, tts) => if dt > 0.0 then m + 1.0 else m
let invariant = (m) => m < 50.0",
        1,
    );
    let found = found.expect("found");
    assert_eq!((found.failure.step, found.acts), (50, vec![]));

    let bad_init = "let init = 1.0\nlet tick = (m, dt, tts) => m\nlet invariant = (m) => m < 1.0";
    assert_eq!(find(bad_init, 1).1.expect("found").failure.step, 0);
}

#[test]
fn effects_answer_from_the_run_alone() {
    // A save, a request, the clock and a die: each must answer, and never
    // from this machine.
    let game = load(
        "type Msg =
  | Loaded(slot: Option.t<float>)
  | Got(response: Net.HttpResponse)
  | Now(t: float)
  | Rolled(r: float)
let init = { step: 0.0, saved: 0.0, failed: false, now: 0.0, rolls: [] }
let tick = (m, dt, tts) =>
  if dt == 0.0 then m else // the bootstrap
  let next = { m with step: m.step + 1.0 } in
  if m.step == 0.0 then
    (next, Effect.batch([
      Persistence.save(\"play-test-slot\", 7.0),
      Persistence.load(\"play-test-slot\", Loaded),
      Effect.httpGet(\"https://example.invalid/\", Got),
      Effect.now(Now),
      Effect.random(Rolled)]))
  else next
let update = (m, msg) =>
  match msg with
  | Loaded(slot) => { m with saved: Option.defaultValue(0.0, slot) }
  | Got(result) => { m with failed: match result with | Net.Failure(_) => true | _ => false }
  | Now(t) => { m with now: t }
  | Rolled(r) => { m with rolls: [r] }
let invariant = (m) =>
  not (m.step >= 5.0 && m.saved == 7.0 && m.failed && m.now > 1700000000.0 && m.now < 1700000001.0
    && List.length(m.rolls) == 1.0)",
    );
    let failure = play_faults(&game, &[]).expect("every effect answered");
    assert_eq!(failure.step, 5);
}

#[test]
fn an_error_between_steps_is_a_failure() {
    // Each reaches `update`, which raises, before a step begins.
    let types = "type Msg = | Got(r: Net.HttpResponse) | Now(t: float)
let update = (m, msg) => match [m] with | [] => m\n";
    let answer = "let init = 0.0
let tick = (m, dt, tts) =>
  if m == 0.0 then (1.0, Effect.httpGet(\"https://example.invalid/\", Got)) else m";
    let key = "let init = 0.0
let input = (m, key, isDown) => if isDown then (m, Effect.now(Now)) else m
let tick = (m, dt, tts) => m";
    let sampled = "let init = 0.0
let sampledInput = (m, i: Input.snapshot) =>
  if List.isEmpty(i.pressedKeys) then m else (m, Effect.now(Now))
let tick = (m, dt, tts) => m";
    for (game, acts) in [(answer, 0), (key, 1), (sampled, 1)] {
        let found = find(&format!("{types}{game}"), 1).1.expect(game);
        assert!(
            matches!(found.failure.kind, Kind::Error { .. }),
            "{:?}",
            found.failure
        );
        assert_eq!((found.failure.step, found.acts.len()), (1, acts), "{game}");
    }
}

#[test]
fn a_draw_error_does_not_hide_the_input_error_before_it() {
    let _playing = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
    // Both raise at step 10, which is drawn.
    let source = "let init = 0.0
let input = (m, key, isDown) => match [m] with | [] => m
let tick = (m, dt, tts) => m
let draw = (m, tts) => match (if tts > 0.16 then [m] else []) with
  | [] => Frame.create2D(Camera2D.create(20.0, 12.0), Sprite.circle(Color.rgb(1.0, 0.4, 0.7), 1.0))";
    let sources = vec![("game.fun".to_string(), source.to_string())];
    let game = Game::load(sources, EntryRole::Prefix(String::new())).expect("loads");
    let press = Act { at: 10, hold: 1, input: Input::Key(Key::A) };
    for (acts, raised) in [(vec![press], "input"), (vec![], "draw")] {
        let failure = play(&game, 1, &acts, &[], HostFaults::default(), 10).expect("plays").expect("fails");
        assert_eq!(failure.step, 10);
        assert!(matches!(&failure.kind, Kind::Error { entry, .. } if entry == raised), "{failure:?}");
    }
}

#[test]
fn a_game_that_holds_its_invariant_passes() {
    let (_, found) = find(
        "let init = 0.0
let input = (m, key, isDown) => match key with | Key.A => Math.min(5.0, m + 1.0) | _ => m
let tick = (m, dt, tts) => m
let invariant = (m) => m <= 5.0",
        3,
    );
    assert!(found.is_none(), "{found:?}");
}

#[test]
fn a_failures_picture_is_the_steps_up_to_it() {
    let (game, found) = find(
        "let init = { x: 0.0 }
let input = (m, key, isDown) => if isDown && key == Key.D && m.x > 0.1 then { m with x: m.x + 100.0 } else m
let tick = (m, dt, tts) => { m with x: m.x + dt }
let invariant = (m) => m.x < 100.0
let draw = (m, tts) => Frame.create(
  Camera3D.lookAt(Vec3.make(m.x, 0.0, -9.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())",
        20,
    );
    let found = found.expect("found");
    let step = found.failure.step;
    let _playing = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
    let drawn = picture(&game, found.game, &found.acts, &found.faults, found.failure.host).expect("plays").expect("fails");
    assert_eq!(drawn.heading, format!("INVARIANT FAILED AT STEP {step}"));
    assert!(drawn.details.changed[0].starts_with("x: "), "{:?}", drawn.details);
    let eyes: Vec<f32> = drawn.frames.iter().map(|(frame, _)| frame.camera.eye[0]).collect();
    assert!(eyes.len() > 1 && eyes.is_sorted(), "oldest first: {eyes:?}");
    assert!(*eyes.last().unwrap() >= 100.0, "ends on the failure: {eyes:?}");
    assert!(picture(&game, found.game, &[], &[], HostFaults::default()).expect("plays").is_none(), "nothing fails");
}

#[test]
fn a_failure_no_recorded_step_shows_has_a_picture_if_it_can_be_drawn() {
    let tick = "\nlet tick = (m, dt, tts) => m";
    let raise = "match [m] with | [] => m";
    for (game, heading, frames) in [
        (format!("let init = 1.0{tick}\nlet invariant = (m) => m < 1.0"), "INVARIANT FAILED AT STEP 0", 1),
        (format!("let init = 1.0\nlet input = (m, key, isDown) => {raise}{tick}"), "ERROR AT STEP 1 (STEP 0 SHOWN)", 1),
        // `draw` is fine: only `ui` fails.
        (format!("let init = 1.0{tick}\nlet ui = (m) => {raise}"), "ERROR AT STEP 0", 1),
        // Drawn at step 40, which fails: the last pick that draws is step 37.
        (format!("let init = 1.0{tick}
let draw = (m, tts) => match (if tts > 0.66 then [m] else []) with
  | [] => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -9.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())"),
            "ERROR AT STEP 40 (STEP 37 SHOWN)", 13),
        // Steps 0 and 10 draw, but none of the picks (20, 17, 14, 11, …).
        (format!("let init = 1.0{tick}
let draw = (m, tts) => match (if tts < 0.01 || Math.abs(tts - 0.1667) < 0.005 then [] else [m]) with
  | [] => Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -9.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())"),
            "ERROR AT STEP 20 (STEP 10 SHOWN)", 1),
    ] {
        let (loaded, found) = find(&game, 1);
        let found = found.expect(&game);
        let _playing = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
        let drawn = picture(&loaded, found.game, &found.acts, &found.faults, found.failure.host).expect("plays").expect("fails");
        assert_eq!((drawn.heading.as_str(), drawn.frames.len()), (heading, frames), "{game}");
    }
    // `draw` fails too, whether or not it is what failed first.
    for invariant in ["", "\nlet invariant = (m) => m < 1.0"] {
        let game = format!("let init = 1.0{tick}\nlet draw = (m, tts) => {raise}{invariant}");
        let (loaded, found) = find(&game, 1);
        let found = found.expect("found");
        let _playing = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
        assert!(picture(&loaded, found.game, &found.acts, &found.faults, found.failure.host).is_err_and(|e| e.contains("never drew")));
    }
}

#[test]
fn a_failure_in_the_first_step_shows_the_frame_before_it() {
    // A moves the ball, then S fails before the step is recorded.
    let game = "let init = 1.0
let input = (m, key, isDown) => if key == Key.A then 5.0 else if key == Key.S then match [m] with | [] => m else m
let tick = (m, dt, tts) => m
let draw = (m, tts) => Frame.create2D(Camera2D.create(20.0, 12.0), Sprite.circle(Color.rgb(1.0, 0.4, 0.7), m))";
    let sources = vec![("game.fun".to_string(), game.to_string())];
    let game = Game::load(sources, EntryRole::Prefix(String::new())).expect("loads");
    let _playing = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
    let tap = |key| Act { at: 1, hold: 1, input: Input::Key(key) };
    let shown = |acts: &[Act]| {
        let drawn = picture(&game, 1, acts, &[], HostFaults::default()).expect("plays").expect("fails");
        assert_eq!((drawn.heading.as_str(), drawn.frames.len()), ("ERROR AT STEP 1 (STEP 0 SHOWN)", 1));
        serde_json::to_string(&drawn.frames[0].0).unwrap()
    };
    assert_eq!(shown(&[tap(Key::A), tap(Key::S)]), shown(&[tap(Key::S)]));
}

#[test]
fn terrain_holds_a_body_up() {
    struct Png(Vec<u8>);
    impl ProjectReader for Png {
        fn read(&self, path: &str) -> Result<Arc<[u8]>, ProjectReadError> {
            match path {
                "hill.png" => Ok(self.0.clone().into()),
                _ => Err(ProjectReadError::Unreadable("missing".to_string())),
            }
        }
        fn exists(&self, path: &str) -> bool {
            path == "hill.png"
        }
    }
    let mut png = std::io::Cursor::new(Vec::new());
    let samples = image::ImageBuffer::from_pixel(8, 8, image::Luma([32768u16]));
    image::DynamicImage::ImageLuma16(samples)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    set_project_reader(Some(Arc::new(Png(png.into_inner()))));

    // Halfway up 0..10, so the ball rests at 5.5. It would pass 0 in a second.
    let game = |file: &str| {
        format!(
            "let ground = Terrain.heightmap(Asset.texture(\"{file}\"), 40.0, 40.0, 0.0, 10.0)
let groundTag = Physics.tag(\"ground\")
let ballTag = Physics.tag(\"ball\")
let init = 8.0
let physics = (m) => Physics.scene(Vec3.make(0.0, -9.81, 0.0), [
  Physics.heightfield(groundTag, ground),
  Physics.dynamic(ballTag, Physics.sphere(0.5)) |> Physics.at(Vec3.make(0.0, 8.0, 0.0))])
let tick = (m, dt, tts) => if tts > 0.1 then Physics.position(ballTag).y else m
let invariant = (m) => m > 4.0"
        )
    };
    assert!(find(&game("hill.png"), 1).1.is_none());

    let _playing = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
    let sources = vec![("game.fun".to_string(), game("gone.png") + DRAW)];
    let game = Game::load(sources, EntryRole::Prefix(String::new())).expect("loads");
    let error = search(&game, 1)
        .err()
        .expect("terrain it can't read stops it");
    assert!(error.contains("gone.png"), "{error}");
}

/// How `source` fails under `faults`, with no input, within 100 steps.
fn play_faults(game: &Game, faults: &[Fault]) -> Option<Failure> {
    let _playing = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
    play(game, 1, &[], faults, HostFaults::default(), 100).expect("plays")
}

/// Sends requests 1, 2 and 3 in one batch at step 1, and fails once all have
/// answered; its failure's text has the answers in order.
const THREE: &str = r#"type Msg = | Got(n: float, r: Net.HttpResponse)
let init = { step: 0.0, got: [] }
let ask = (n: float) => Effect.httpGet($"https://example.invalid/{n}", (r) => Got(n, r))
let tick = (m, dt, tts) =>
  if dt == 0.0 then m else
  let next = { m with step: m.step + 1.0 } in
  if m.step == 0.0 then (next, Effect.batch([ask(1.0), ask(2.0), ask(3.0)])) else next
let update = (m, msg) => match msg with
  | Got(n, r) =>
    let answer = (match r with
      | Net.Response(status, body) => $"{status} {body}"
      | Net.Failure(e) => "failed") in
    { m with got: List.append([$"{n}@{m.step} {answer}"], m.got) }
let invariant = (m) => List.length(m.got) < 3.0"#;

#[test]
fn each_fault_reaches_the_game_as_a_host_would_answer() {
    let game = load(THREE);
    let fault = |request, late, answer| Fault { request, late, answer };
    let answers = |faults: &[Fault]| {
        let failure = play_faults(&game, faults).expect("all answered");
        assert_eq!(failure.requests, [1, 2, 3].map(|n| format!("GET https://example.invalid/{n}")));
        let (_, got) = failure.message.split_once("got: ").expect(&failure.message);
        (failure.step, got.split_once(']').expect(got).0.to_string())
    };
    // Sent at step 1, answered at step 2, where the model's count is 1.
    assert_eq!(answers(&[]), (2, r#"["1@1 failed", "2@1 failed", "3@1 failed""#.to_string()));
    let (step, got) = answers(&[
        fault(1, 0, Answer::Status(503)),
        fault(2, 0, Answer::Empty),
        fault(3, 0, Answer::Garbled),
    ]);
    assert_eq!(step, 2);
    assert!(got.contains("1@1 503 <html>") && got.contains(r#""2@1 200 ""#) && got.contains("3@1 200 <html>"), "{got}");
    // Late, out of order, and in the order sent where they land together.
    let (step, got) = answers(&[
        fault(1, 7, Answer::Failure),
        fault(2, 3, Answer::Status(404)),
        fault(3, 3, Answer::Empty),
    ]);
    assert_eq!(step, 9);
    let order: Vec<_> = got.match_indices('@').map(|(i, _)| &got[i - 1..i + 2]).collect();
    assert_eq!(order, ["2@4", "3@4", "1@8"], "{got}");
    // One the game never lives to see.
    assert!(play_faults(&game, &[fault(2, STEPS, Answer::Empty)]).is_none());
}

/// A page per press of Right. An answer shows the page it is for.
const PAGES: &str = r#"type Msg = | Got(page: float, r: Net.HttpResponse)
let init = { page: 1.0, shown: 1.0, waiting: 0.0 }
let input = (m, key, isDown) =>
  if isDown && key == Key.Right then
    let page = m.page + 1.0 in
    ({ m with page: page, waiting: m.waiting + 1.0 },
     Effect.httpGet($"https://me:secret@example.invalid/scores?page={page}", (r) => Got(page, r)))
  else m
let tick = (m, dt, tts) => m
let update = (m, msg) => match msg with
  | Got(page, r) => { m with shown: page, waiting: m.waiting - 1.0 }
let invariant = (m) => m.waiting > 0.0 || m.shown == m.page"#;

#[test]
fn a_late_answer_over_a_newer_page_is_found() {
    let found = find(PAGES, 20).1.expect("found");
    // The least it takes: two presses, and the first's answer after the second's.
    assert!(found.acts.len() == 2 && found.acts.iter().all(|a| a.input == Input::Key(Key::Right)), "{:?}", found.acts);
    // Sent at steps 1 and 3, and answered at steps 5 and 4.
    assert_eq!(found.faults, [Fault { request: 1, late: 3, answer: Answer::Failure }]);
    assert_eq!(found.failure.step, 5);
    assert_eq!(found.failure.requests, ["GET …@example.invalid/scores?…"; 2]);
    // The same games every time.
    let again = find(PAGES, 20).1.expect("found again");
    assert_eq!((again.game, again.acts, again.faults), (found.game, found.acts, found.faults));

    let fixed = PAGES.replace("Got(page, r) =>", "Got(page, r) => if page != m.page then { m with waiting: m.waiting - 1.0 } else");
    assert!(find(&fixed, 20).1.is_none());
}

#[test]
fn only_the_fault_that_matters_is_kept_and_on_the_first_request_that_shows_it() {
    // An empty body reads as a best score of 0. An answer comes per press.
    let game = r#"type Msg = | Got(r: Net.HttpResponse)
let init = { best: 50.0 }
let input = (m, key, isDown) =>
  if isDown && key == Key.Space then (m, Effect.httpGet("https://example.invalid/best", Got)) else m
let tick = (m, dt, tts) => m
let best = (r) => match r with
  | Net.Response(status, body) =>
    if status == 200.0 && not Text.contains("<", body) then Option.Some(Text.parseFloat(body)) else Option.None
  | Net.Failure(e) => Option.None
let update = (m, msg) => match msg with
  | Got(r) => { m with best: Option.defaultValue(m.best, best(r)) }
let invariant = (before, after) => after.best >= before.best"#;
    let (loaded, found) = find(game, 20);
    let found = found.expect("found");
    assert_eq!(found.faults, [Fault { request: 1, late: 0, answer: Answer::Empty }]);
    assert_eq!((found.failure.step, input(&found)), (2, vec!["step 1: tap Space".to_string()]));

    // As a longer game finds it: on the third request, among others.
    let _playing = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
    let acts: Vec<Act> = [5, 20, 40].map(|at| Act { at, hold: 3, input: Input::Key(Key::Space) }).into();
    let faults = vec![
        Fault { request: 1, late: 9, answer: Answer::Garbled },
        Fault { request: 2, late: 0, answer: Answer::Status(429) },
        Fault { request: 3, late: 33, answer: Answer::Empty },
    ];
    let failure = play(&loaded, 1, &acts, &faults, HostFaults::default(), STEPS).expect("plays").expect("fails");
    assert_eq!((failure.step, failure.requests.len()), (74, 3));
    let shrunk = shrink(&loaded, Found { game: 1, failure, acts, faults });
    assert_eq!((shrunk.failure.step, shrunk.acts, shrunk.faults), (2, found.acts, found.faults));
}

#[test]
fn many_faults_leave_runs_to_shorten_the_input() {
    // Two in five requests must be answered empty; the keys do nothing.
    let game = "type Msg = | Got(r: Net.HttpResponse)
let init = { empty: 0.0, presses: 0.0 }
let input = (m, key, isDown) => if key == Key.Space then { m with presses: m.presses + 1.0 } else m
let tick = (m, dt, tts) => (m, Effect.httpGet(\"https://example.invalid/\", Got))
let update = (m, msg) => match msg with
  | Got(r) => (match r with
    | Net.Response(status, body) => if body == \"\" then { m with empty: m.empty + 1.0 } else m
    | Net.Failure(e) => m)
let invariant = (m) => m.empty < 60.0";
    let found = find(game, 1).1.expect("found");
    assert!(found.faults.len() >= 60, "{}", found.faults.len());
    assert_eq!(found.acts, []);
}

#[test]
fn a_status_that_matters_is_not_reported_as_an_empty_answer() {
    // 503 and an empty 200 both break it; 500, 404 and a failure don't.
    let game = load("type Msg = | Got(r: Net.HttpResponse)
let init = true
let tick = (m, dt, tts) => if dt == 0.0 then (m, Effect.httpGet(\"https://example.invalid/\", Got)) else m
let update = (m, msg) => match msg with
  | Got(r) => (match r with
    | Net.Response(status, body) => status != 503.0 && body != \"\"
    | Net.Failure(e) => m)
let invariant = (m) => m");
    let faults = vec![Fault { request: 1, late: 0, answer: Answer::Status(503) }];
    let failure = play_faults(&game, &faults).expect("fails");
    let _playing = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
    let shrunk = shrink(&game, Found { game: 1, failure, acts: vec![], faults: faults.clone() });
    assert_eq!(shrunk.faults, faults);
}

#[test]
fn an_unanswered_request_keeps_the_delay_it_needs() {
    // Gives up waiting at half a second, badly.
    let game = "type Msg = | Got(r: Net.HttpResponse)
let init = { waited: 0.0, waiting: true }
let tick = (m, dt, tts) =>
  if dt == 0.0 then (m, Effect.httpGet(\"https://example.invalid/\", Got)) else
  if m.waiting then { m with waited: m.waited + 1.0 } else m
let update = (m, msg) => { m with waiting: false }
let invariant = (m) => m.waited < 30.0";
    let found = find(game, 40).1.expect("found");
    // Sent at step 0, so on time is step 1: 29 late is step 30, before its tick.
    assert_eq!(found.faults, [Fault { request: 1, late: 30, answer: Answer::Failure }]);
}

#[test]
fn a_replay_file_plays_its_faults() {
    let (game, found) = find(PAGES, 20);
    let found = found.expect("found");
    let text = Replay::new(game.fingerprint, &found).to_json();
    assert!(text.contains("\"version\": 2"), "{text}");
    let kept = Replay::parse(&text).expect("parses");
    let _playing = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
    let failed = |faults: &[Fault]| play(&game, kept.game, &kept.acts, faults, kept.host, STEPS).expect("plays").map(|f| f.step);
    assert_eq!(failed(&kept.faults), Some(found.failure.step));
    assert_eq!(failed(&[]), None, "the fault is what does it");
}

#[test]
fn faults_do_not_change_the_input_drawn() {
    let _playing = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
    let source = "let init = 0.0
let input = (m, key, isDown) => if isDown && key == Key.Space then m + 1.0 else m
let tick = (m, dt, tts) => m
let invariant = (m) => m < 40.0";
    let first = |source: &str| search(&load(source), 1).expect("plays").expect("fails");
    let quiet = first(source);
    // Drawing game 1's input differently would change what every run finds.
    assert_eq!(quiet.failure.step, 1072);
    let asks = source.replace("then m + 1.0", "then (m + 1.0, Effect.httpGet(\"https://example.invalid/\", Got))")
        + "\ntype Msg = | Got(r: Net.HttpResponse)\nlet update = (m, msg) => m";
    let asks = first(&asks);
    assert_eq!((asks.failure.step, asks.acts), (quiet.failure.step, quiet.acts));
    assert_eq!(asks.failure.requests.len(), 39);
}

#[test]
fn a_missing_load_survives_shrinking_and_replay() {
    let source = r#"
type Msg = | Loaded(slot: Option.t<float>)
let init = { started: false, seen: [] }
let tick = (m, dt, tts) => m
let input = (m, key, down) =>
  if down && key == Key.Space && not m.started then
    ({ m with started: true }, Effect.batch([
      Persistence.save("slot", 7.0),
      Persistence.load("slot", Loaded),
      Persistence.load("slot", Loaded)]))
  else m
let update = (m, msg) =>
  match msg with
  | Loaded(slot) => { m with seen: List.cons(Option.defaultValue(0.0, slot), m.seen) }
let invariant = (m) => m.seen != [7.0, 0.0]
"#;
    let (game, found) = find(source, 8);
    let found = found.expect("only the first load missed");
    assert_eq!(found.failure.host.missing_load, Some(1));
    let text = Replay::new(game.fingerprint, &found).to_json();
    assert!(text.contains("\"version\": 3"), "{text}");
    assert!(Replay::parse(&text.replace("\"version\": 3", "\"version\": 1")).is_err());
    assert!(Replay::parse(&text.replace("\"missing_load\": 1", "\"missing_load\": 0")).is_err());
    let kept = Replay::parse(&text).expect("parses");
    let _playing = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
    let fails = |load| play(&game, kept.game, &kept.acts, &kept.faults, HostFaults { missing_load: load, ..kept.host }, 20).unwrap().is_some();
    assert!(fails(kept.host.missing_load));
    assert!(!fails(None));
    assert!(!fails(Some(2)));
    assert_eq!(found.acts.len(), 1);
}

#[test]
fn the_second_load_counts_across_slots() {
    let source = r#"
type Msg = | Loaded(slot: Option.t<float>)
let init = { started: false, seen: [] }
let tick = (m, dt, tts) =>
  if m.started || dt == 0.0 then m else
    ({ m with started: true }, Effect.batch([
      Persistence.save("a", 1.0), Persistence.save("b", 2.0),
      Persistence.load("a", Loaded), Persistence.load("b", Loaded),
      Persistence.load("a", Loaded), Persistence.load("b", Loaded)]))
let update = (m, msg) =>
  match msg with
  | Loaded(slot) => { m with seen: List.cons(Option.defaultValue(0.0, slot), m.seen) }
let invariant = (m) => m.seen != [2.0, 1.0, 0.0, 1.0]
"#;
    let (_, found) = find(source, 4);
    let found = found.expect("only load two missed");
    assert_eq!((found.game, found.failure.host.missing_load), (4, Some(2)));
}

fn assert_fault_needed(game: &Game, kept: &Replay, other: HostFaults) {
    let _playing = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
    let fails = |host| play(game, kept.game, &kept.acts, &kept.faults, host, 40).unwrap().is_some();
    assert!(fails(kept.host));
    assert!(!fails(HostFaults::default()));
    assert!(!fails(other));
}

#[test]
fn a_late_preload_can_finish_after_the_next_one() {
    let source = r#"
type Msg = | First | Second
let init = { started: false, seen: [] }
let tick = (m, dt, tts) =>
  if m.started || dt == 0.0 then m else
    ({ m with started: true }, Effect.batch([
      Effect.preload(Asset.model("background.glb")),
      Effect.preloadThen(Asset.model("a.glb"), First),
      Effect.preloadThen(Asset.model("b.glb"), Second)]))
let update = (m, msg) => { m with seen: List.cons(msg, m.seen) }
let invariant = (m) => m.seen != [First, Second]
"#;
    let (game, found) = find(source, 3);
    let found = found.expect("the second callback beat the first");
    assert_eq!(found.game, 3);
    assert_eq!(found.failure.step, 3);
    let text = Replay::new(game.fingerprint, &found).to_json();
    let kept = Replay::parse(&text).expect("parses");
    assert_eq!(kept.host.late_preload, Some(LatePreload { request: 1, late: 1 }));
    for (from, to) in [("version\": 4", "version\": 3"), ("request\": 1", "request\": 0"),
                       ("late\": 1", "late\": 0"), ("late\": 1", "late\": 9999")] {
        assert!(Replay::parse(&text.replace(from, to)).is_err(), "{from}");
    }
    assert_fault_needed(&game, &kept, HostFaults { late_preload: Some(LatePreload { request: 2, late: 1 }), ..kept.host });
}

#[test]
fn a_failed_worker_job_skips_cancelled_and_duplicate_requests() {
    let source = r#"
type Msg = | Done(r: Result.t<float, Job.error>)
let twice = (x) => x * 2.0
let init = { started: false, seen: [] }
let tick = (m, dt, tts) =>
  if m.started || dt == 0.0 then m else
    ({ m with started: true }, Effect.batch([
      Job.run("a", twice, 7.0, Done), Job.cancel("a"),
      Job.run("a", twice, 1.0, Done), Job.run("a", twice, 9.0, Done),
      Job.run("b", twice, 2.0, Done), Job.run("c", twice, 3.0, Done)]))
let update = (m, msg) =>
  match msg with
  | Done(result) =>
    let n = match result with
      | Result.Ok(value) => value
      | Result.Error(e) => (match e with | Job.Failed(_) => -1.0 | _ => -2.0)
    in { m with seen: List.cons(n, m.seen) }
let invariant = (m) => m.seen != [6.0, -1.0, 2.0]
"#;
    let (game, found) = find(source, 7);
    let found = found.expect("only the second live worker job failed");
    assert_eq!(found.game, 7);
    let text = Replay::new(game.fingerprint, &found).to_json();
    let kept = Replay::parse(&text).expect("parses");
    assert_eq!(kept.host, HostFaults { failed_job: Some(2), ..Default::default() });
    assert!(Replay::parse(&text.replace("\"version\": 5", "\"version\": 4")).is_err());
    assert!(Replay::parse(&text.replace("\"failed_job\": 2", "\"failed_job\": 0")).is_err());
    assert_fault_needed(&game, &kept, HostFaults { failed_job: Some(1), ..kept.host });
}

#[test]
fn a_refusal_reaches_only_the_selected_connection() {
    let source = r#"
type Msg = | First(ev: Net.NetEvent) | Second(ev: Net.NetEvent)
let init = 0.0
let tick = (m, dt, tts) => m
let subscriptions = (m) => Sub.batch([
  Sub.connect("ws://first.invalid", First),
  Sub.connect("ws://first.invalid", First),
  Sub.connect("ws://second.invalid", Second)])
let update = (m, msg) =>
  match msg with
  | First(_) => -1.0
  | Second(ev) => (match ev with | Net.Error(id, _) => id | _ => -1.0)
let invariant = (m) => m != 2.0
"#;
    let (game, found) = find(source, 3);
    let found = found.expect("the second connection was refused");
    assert_eq!(found.game, 3);
    let text = Replay::new(game.fingerprint, &found).to_json();
    let kept = Replay::parse(&text).expect("parses");
    assert_eq!(kept.host, HostFaults { refused_connection: Some(2), ..Default::default() });
    assert!(!text.contains("second.invalid"));
    assert!(Replay::parse(&text.replace("\"version\": 6", "\"version\": 5")).is_err());
    assert!(Replay::parse(&text.replace("\"refused_connection\": 2", "\"refused_connection\": 0")).is_err());
    assert_fault_needed(&game, &kept, HostFaults { refused_connection: Some(1), ..kept.host });
}

#[test]
fn a_late_connection_shrinks_to_the_first_bad_step() {
    let source = r#"
type Msg = | Event(ev: Net.NetEvent)
let init = { ticks: 0.0, late: false }
let tick = (m, dt, tts) => if dt == 0.0 then m else { m with ticks: m.ticks + 1.0 }
let subscriptions = (m) => Sub.connect("ws://game.invalid", Event)
let update = (m, msg) =>
  match msg with
  | Event(ev) =>
    (match ev with
     | Net.Connected(id) => { m with late: id == 1.0 && m.ticks >= 4.0 }
     | _ => m)
let invariant = (m) => not m.late
"#;
    let (game, found) = find(source, 4);
    let found = found.expect("late connection");
    assert_eq!(found.game, 4);
    assert_eq!(found.failure.step, 5);
    let text = Replay::new(game.fingerprint, &found).to_json();
    let kept = Replay::parse(&text).expect("parses");
    let conn = ConnectionTiming { attempt: 1, late: 4, disconnect_after: 0 };
    assert_eq!(kept.host.connection, Some(conn));
    assert_fault_needed(&game, &kept, HostFaults {
        connection: Some(ConnectionTiming { late: 3, ..conn }), ..kept.host
    });
    for (from, to) in [
        ("version\": 7", "version\": 6"),
        ("attempt\": 1", "attempt\": 0"),
        ("late\": 4", "late\": 1801"),
        ("disconnect_after\": 0", "disconnect_after\": 1801"),
        ("\"connection\":", "\"refused_connection\": 1, \"connection\":"),
    ] {
        assert!(Replay::parse(&text.replace(from, to)).is_err(), "{from}: {text}");
    }
}

#[test]
fn resubscribing_does_not_receive_a_stale_open_or_disconnect() {
    let source = r#"
type Msg = | Event(ev: Net.NetEvent)
let init = { ticks: 0.0, stale: false }
let tick = (m, dt, tts) => if dt == 0.0 then m else { m with ticks: m.ticks + 1.0 }
let subscriptions = (m) =>
  if m.ticks == 3.0 then Sub.none() else Sub.connect("ws://game.invalid", Event)
let update = (m, msg) => { m with stale: m.ticks >= 4.0 }
let invariant = (m) => not m.stale
"#;
    let _playing = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
    let game = load(source);
    let fails = |attempt, late, disconnect_after| {
        let host = HostFaults {
            connection: Some(ConnectionTiming { attempt, late, disconnect_after }),
            ..Default::default()
        };
        play(&game, 1, &[], &[], host, 15).unwrap().is_some()
    };
    assert!(!fails(1, 8, 0));
    assert!(!fails(1, 0, 8));
    assert!(fails(2, 0, 0));
}
