//! `Shape::Compound` (`Physics.compound`): several solid shapes in one body.

use super::{
    Blast, Body, CharacterSettings, Command, Falloff, PhysicsCommand, PhysicsScene, Shape, ShapePart, Simulatable,
    SweepFilter, Timeline, TimelineLog, World, FIXED_DT,
};

const GRAVITY: [f32; 3] = [0.0, -9.81, 0.0];
const UPRIGHT: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

fn cuboid(extents: [f32; 3]) -> Shape {
    Shape::Cuboid { extents }
}

fn part(extents: [f32; 3], position: [f32; 3]) -> ShapePart {
    ShapePart { shape: cuboid(extents), position, rotation: UPRIGHT }
}

fn compound(parts: Vec<ShapePart>) -> Shape {
    Shape::Compound { parts: parts.into() }
}

/// An open box around the body's origin: 1 m wide, a floor 0.1 thick with its
/// top at y = 0, and walls 0.6 high.
fn cup() -> Shape {
    let wall = |x, z| {
        let across = |at: f32| if at == 0.0 { 1.0 } else { 0.1 };
        part([across(x), 0.6, across(z)], [x, 0.3, z])
    };
    compound(vec![
        part([1.0, 0.1, 1.0], [0.0, -0.05, 0.0]),
        wall(0.45, 0.0),
        wall(-0.45, 0.0),
        wall(0.0, 0.45),
        wall(0.0, -0.45),
    ])
}

/// A bar along X with a heavy cube at its +X end.
fn hammer() -> Shape {
    compound(vec![part([1.0, 0.1, 0.1], [0.0; 3]), part([0.4, 0.4, 0.4], [0.7, 0.0, 0.0])])
}

/// A slab whose top face is y = 0.
fn ground() -> Body {
    Body::fixed("ground".to_string(), cuboid([40.0, 0.2, 40.0])).at([0.0, -0.1, 0.0])
}

fn ball(at: [f32; 3]) -> Body {
    Body::dynamic("ball".to_string(), Shape::Sphere { radius: 0.15 }).at(at)
}

fn scene(bodies: Vec<Body>) -> PhysicsScene {
    PhysicsScene::create(GRAVITY, bodies)
}

fn world(bodies: Vec<Body>) -> World {
    let mut w = World::new(GRAVITY);
    w.reconcile(&scene(bodies));
    w
}

fn step(w: &mut World, steps: usize) {
    for _ in 0..steps {
        w.step_fixed();
    }
}

fn at(w: &World, tag: &str) -> [f32; 3] {
    w.body_transform(tag).unwrap().0
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.02
}

/// The hollow is hollow for every kind of body: a ball dropped in rests on
/// the cup's own floor, inside its walls.
#[test]
fn a_ball_dropped_in_a_cup_stays_in_it() {
    for cup in [
        Body::fixed("cup".to_string(), cup()).at([0.0, 0.1, 0.0]),
        Body::kinematic("cup".to_string(), cup()).at([0.0, 0.1, 0.0]),
        Body::dynamic("cup".to_string(), cup()).at([0.0, 0.1, 0.0]).with_mass(5.0),
    ] {
        let kind = cup.kind;
        let mut w = world(vec![ground(), cup, ball([-0.2, 1.0, 0.0]).with_velocity([1.0, 0.0, 0.0])]);
        step(&mut w, 300);
        let ([x, y, z], [cx, cy, cz]) = (at(&w, "ball"), at(&w, "cup"));
        assert!(near(y - cy, 0.15), "{kind:?}: on its floor: {y} over {cy}");
        assert!((x - cx).abs() < 0.3 && (z - cz).abs() < 0.3, "{kind:?}: inside its walls: {x} {z}");
        assert!(near(cy, 0.1), "{kind:?}: the cup stands: {cy}");
    }
}

/// A dynamic compound balances about its parts' shared centre of mass, not
/// its origin: it spins about the head side of the bar.
#[test]
fn the_mass_is_the_parts_together() {
    let spin = |body: Body| {
        let mut w = World::new([0.0; 3]);
        w.reconcile(&PhysicsScene::create([0.0; 3], vec![body]));
        w.queue_command(PhysicsCommand::SetAngularVelocity {
            tag: "hammer".to_string(),
            angular_velocity: [0.0, std::f32::consts::PI, 0.0],
        });
        // Half a turn: the origin ends up mirrored through the centre of mass.
        for _ in 0..60 {
            w.step_frame(FIXED_DT);
        }
        at(&w, "hammer")[0] / 2.0
    };
    // 0.01 m³ at x = 0 and 0.064 m³ at x = 0.7.
    let center = 0.064 * 0.7 / 0.074;
    let hammer = Body::dynamic("hammer".to_string(), hammer());
    assert!(near(spin(hammer.clone()), center), "{}", spin(hammer.clone()));
    // `mass` scales the whole; the balance point stays.
    assert!(near(spin(hammer.clone().with_mass(9.0)), center));

    // Two parts in the same place weigh twice, so the balance moves to them.
    let doubled = part([0.4, 0.4, 0.4], [0.7, 0.0, 0.0]);
    let doubled = compound(vec![part([1.0, 0.1, 0.1], [0.0; 3]), doubled.clone(), doubled]);
    let moved = 0.128 * 0.7 / 0.138;
    assert!(near(spin(Body::dynamic("hammer".to_string(), doubled)), moved));

    // Density 1 per m³ over both parts, or exactly the declared mass.
    for (body, mass) in [(hammer.clone(), 0.074), (hammer.with_mass(9.0), 9.0)] {
        let mut w = world(vec![body]);
        w.queue_command(PhysicsCommand::ApplyImpulse { tag: "hammer".to_string(), impulse: [mass, 0.0, 0.0] });
        w.step_frame(FIXED_DT);
        let vx = w.body_velocity("hammer").unwrap()[0];
        assert!((vx - 1.0).abs() < 1e-3, "{mass} kg: {vx}");
    }
}

/// A part's pose turns with the part, then with the body.
#[test]
fn parts_are_placed_in_the_bodys_axes() {
    let s = std::f32::consts::FRAC_1_SQRT_2;
    // A bar along Z, turned to lie along X, 1 m up its body.
    let bar = ShapePart { shape: cuboid([0.2, 0.2, 2.0]), position: [0.0, 1.0, 0.0], rotation: [0.0, s, 0.0, s] };
    let post = compound(vec![part([0.2, 0.2, 0.2], [0.0; 3]), bar]);
    let mut w = world(vec![Body::fixed("post".to_string(), post.clone())]);
    let down = |w: &World, x, z| w.raycast([x, 3.0, z], [0.0, -1.0, 0.0], 10.0).map(|hit| hit.position[1]);
    step(&mut w, 1);
    assert!(near(down(&w, 0.9, 0.0).unwrap(), 1.1), "the bar's end");
    assert!(down(&w, 0.0, 0.9).is_none(), "nothing along Z");

    // The body turned a quarter about Y takes the bar with it.
    w.reconcile(&scene(vec![Body::fixed("post".to_string(), post).facing([0.0, s, 0.0, s])]));
    step(&mut w, 1);
    assert!(near(down(&w, 0.0, 0.9).unwrap(), 1.1));
    assert!(down(&w, 0.9, 0.0).is_none());
}

/// However many parts touch, a pair of bodies begins once and ends once, under
/// the body's one tag.
#[test]
fn a_pair_touching_at_two_parts_is_one_contact() {
    // A table on two legs.
    let table = compound(vec![
        part([2.0, 0.1, 0.5], [0.0, 1.0, 0.0]),
        part([0.1, 1.0, 0.5], [-0.9, 0.5, 0.0]),
        part([0.1, 1.0, 0.5], [0.9, 0.5, 0.0]),
    ]);
    let mut w = world(vec![ground(), Body::dynamic("table".to_string(), table).at([0.0, 0.05, 0.0])]);
    step(&mut w, 120);
    assert!(near(at(&w, "table")[1], 0.0), "on both legs");
    let events: Vec<_> = w.take_events().into_iter().map(|e| (e.started, e.a, e.b)).collect();
    let pair = |started| (started, "ground".to_string(), "table".to_string());
    assert_eq!(events, [pair(true)]);
    assert_eq!(w.touching(|_| true), [("ground", "table", false)].into());

    let lift = PhysicsCommand::Teleport { tag: "table".to_string(), position: [0.0, 5.0, 0.0] };
    w.queue_command(lift);
    w.step_frame(FIXED_DT);
    let ended: Vec<_> = w.take_events().into_iter().map(|e| (e.started, e.a, e.b)).collect();
    assert_eq!(ended, [pair(false)]);
}

/// As a sensor every part detects and none pushes; the gap between them
/// doesn't detect.
#[test]
fn a_sensors_parts_all_detect() {
    let gate = compound(vec![part([0.5, 0.5, 0.5], [-1.0, 0.0, 0.0]), part([0.5, 0.5, 0.5], [1.0, 0.0, 0.0])]);
    let gate = Body::fixed("gate".to_string(), gate).as_sensor();
    for (x, passes) in [(-1.0, true), (0.0, false), (1.0, true)] {
        let mut w = world(vec![gate.clone(), ball([x, 1.0, 0.0])]);
        step(&mut w, 60);
        let events = w.take_events();
        assert_eq!(events.len(), if passes { 2 } else { 0 }, "x = {x}: in and out");
        assert!(events.iter().all(|e| e.sensor));
        assert!(at(&w, "ball")[1] < -3.0, "nothing stopped it");
    }
}

#[test]
fn queries_meet_the_parts_and_their_tag() {
    let mut w = world(vec![Body::fixed("cup".to_string(), cup())]);
    step(&mut w, 1);
    let ray = w.raycast([0.0, 3.0, 0.0], [0.0, -1.0, 0.0], 10.0).unwrap();
    assert_eq!((ray.tag.as_str(), near(ray.position[1], 0.0)), ("cup", true), "down the hollow");
    let ray = w.raycast([0.45, 3.0, 0.0], [0.0, -1.0, 0.0], 10.0).unwrap();
    assert!(near(ray.position[1], 0.6), "the rim");
    assert!(w.raycast_excluding([0.0, 3.0, 0.0], [0.0, -1.0, 0.0], 10.0, Some("cup")).is_none());

    let ball = Shape::Sphere { radius: 0.1 };
    let hit = w.shape_cast(&ball, [0.0, 3.0, 0.0], [0.0, -1.0, 0.0], 10.0, None).unwrap();
    assert!(near(hit.distance, 2.9) && hit.tag == "cup");
    let hit = w.sweep(&ball, ([0.0, 0.3, 0.0], UPRIGHT), ([2.0, 0.3, 0.0], UPRIGHT), SweepFilter::Fixed).unwrap();
    assert!(near(hit.fraction, 0.15) && hit.tag == "cup", "out through a wall: {hit:?}");

    // Pressed into the floor of a moved, turned cup, and less far into the
    // wall it is pushed at: that wall stops it, not only the deepest overlap.
    let s = std::f32::consts::FRAC_1_SQRT_2;
    w.reconcile(&scene(vec![Body::fixed("cup".to_string(), cup()).at([5.0, 1.0, 2.0]).facing([0.0, s, 0.0, s])]));
    step(&mut w, 1);
    for to in [2.311, 4.0] {
        let (from, to) = (([5.0, 1.098, 2.301], UPRIGHT), ([5.0, 1.098, to], UPRIGHT));
        let hit = w.sweep(&ball, from, to, SweepFilter::Fixed).unwrap_or_else(|| panic!("through the wall to {to:?}"));
        assert!(hit.fraction == 0.0 && hit.normal[2] < -0.9, "{hit:?}");
    }
}

/// A fast ball doesn't skip through a part, a blast pushes a compound once,
/// and a character stands on one.
#[test]
fn ccd_blasts_and_characters_meet_it() {
    let wall = compound(vec![part([0.02, 2.0, 2.0], [0.0; 3]), part([0.02, 2.0, 2.0], [0.9, 0.0, 0.0])]);
    // 1.5 m a step, from where every step lands clear of both walls.
    let pair = compound(vec![part([0.1, 0.1, 0.1], [0.0, 0.5, 0.0]), part([0.1, 0.1, 0.1], [0.0, -0.5, 0.0])]);
    for shape in [Shape::Sphere { radius: 0.05 }, pair] {
        let bullet = Body::dynamic("bullet".to_string(), shape).at([-3.5, 0.0, 0.0]).with_velocity([90.0, 0.0, 0.0]);
        for (bullet, stopped) in [(bullet.clone(), false), (bullet.as_continuous(), true)] {
            let mut w = world(vec![Body::fixed("wall".to_string(), wall.clone()), bullet]);
            step(&mut w, 10);
            let x = at(&w, "bullet")[0];
            assert_eq!(x < 0.0, stopped, "x = {x}");
        }
    }

    let mut w = world(vec![Body::dynamic("hammer".to_string(), hammer()).with_mass(2.0)]);
    step(&mut w, 1);
    let blast = Blast { center: [-1.5, 0.0, 0.0], radius: 4.0, strength: 8.0, falloff: Falloff::Linear, lift: 0.0 };
    w.queue_command(PhysicsCommand::Explode(blast));
    w.step_frame(FIXED_DT);
    let vx = w.body_velocity("hammer").unwrap()[0];
    // 1 m from the bar's near end: 8 N·s * (1 - 1/4) over 2 kg.
    assert!((vx - 3.0).abs() < 0.1, "one push: {vx}");

    let settings = CharacterSettings { step_height: 0.3, max_slope: 0.8, snap: 0.2, offset: 0.02 };
    let capsule = Shape::Capsule { half_height: 0.5, radius: 0.2 };
    let hero = Body::character("hero".to_string(), capsule, settings).at([0.0, 1.0, 0.0]);
    let mut w = world(vec![Body::fixed("cup".to_string(), cup()), hero]);
    for _ in 0..60 {
        w.queue_command(PhysicsCommand::Move { tag: "hero".to_string(), translation: [0.05, -0.05, 0.0] });
        w.step_frame(FIXED_DT);
    }
    let [x, y, _] = at(&w, "hero");
    assert!((y - 0.72).abs() < 0.03 && x < 0.25, "in the cup, against its wall: {x} {y}");
    assert_eq!(w.grounded("hero"), Some(true));
}

/// Changing a part rebuilds the body where it is, moving as it was.
#[test]
fn a_changed_part_rebuilds_the_body_in_place() {
    let thrown = |shape| Body::dynamic("cup".to_string(), shape).at([0.0, 9.0, 0.0]).with_velocity([2.0, 0.0, 0.0]);
    let mut w = world(vec![thrown(cup())]);
    step(&mut w, 30);
    let settled = w.snapshot();
    w.reconcile(&scene(vec![thrown(cup())]));
    assert!(w.snapshot() == settled, "the same parts from a fresh list change nothing");

    let (before, velocity) = (w.body_transform("cup"), w.body_velocity("cup"));
    w.reconcile(&scene(vec![thrown(hammer())]));
    assert_eq!((w.body_transform("cup"), w.body_velocity("cup")), (before, velocity));
    step(&mut w, 1);
    let [x, y, _] = at(&w, "cup");
    assert!(w.raycast([x + 0.6, y + 2.0, 0.0], [0.0, -1.0, 0.0], 3.0).is_some(), "the hammer's head");
}

/// A run recorded with a cup tipping a ball out replays bit for bit from any
/// frame, and the declaration and a world with the pair touching survive encoding.
#[test]
fn it_replays_and_serializes() {
    let spill = || {
        let cup = Body::dynamic("cup".to_string(), cup()).at([0.0, 1.5, 0.0]).with_mass(1.0);
        scene(vec![ground(), cup, ball([0.0, 2.0, 0.0])])
    };
    let json = serde_json::to_string(&spill()).unwrap();
    assert_eq!(serde_json::from_str::<PhysicsScene>(&json).unwrap(), spill());

    let state = |w: &World| {
        ["cup", "ball"].map(|tag| (w.body_transform(tag), w.body_velocity(tag), w.body_angular_velocity(tag)))
    };
    let commands = |frame: u64| {
        let mut commands = vec![Command::DeclareScene(spill())];
        if frame == 20 {
            let spin = PhysicsCommand::SetAngularVelocity { tag: "cup".to_string(), angular_velocity: [0.0, 0.0, 9.0] };
            commands.push(Command::Apply(spin));
        }
        commands
    };
    let mut live = World::new(GRAVITY);
    let mut log = TimelineLog::keyframes(8);
    let mut ends = Vec::new();
    for frame in 0..90 {
        log.record(frame, &live, &commands(frame));
        live.step(&commands(frame));
        ends.push(live.snapshot());
    }
    let [x, _, z, _] = live.body_transform("cup").unwrap().1;
    assert!(x * x + z * z > 0.05, "it tipped");
    for from in [1, 20, 21, 53] {
        let mut replayed = World::new(GRAVITY);
        log.seek(from, &mut replayed);
        for frame in from..90 {
            replayed.step(&commands(frame));
            assert!(replayed.snapshot() == ends[frame as usize], "frame {frame} from {from}");
        }
    }

    // At rest on the fused floor, so two compounds share a contact cache.
    let mut resting = world(vec![ground(), Body::dynamic("cup".to_string(), cup()).at([0.0, 0.1, 0.0]), ball([0.0, 0.5, 0.0])]);
    step(&mut resting, 40);
    assert_eq!(resting.touching(|tag| tag == "cup").len(), 2, "the ground and the ball");
    let mut restored = World::new(GRAVITY);
    restored.restore(&resting.snapshot()).unwrap();
    assert_eq!(state(&restored), state(&resting));
    kick(&mut resting);
    kick(&mut restored);
    assert_eq!(state(&restored), state(&resting));
}

fn kick(w: &mut World) {
    w.queue_command(PhysicsCommand::ApplyImpulse { tag: "cup".to_string(), impulse: [0.5, 0.2, 0.1] });
    for _ in 0..30 {
        w.step_frame(FIXED_DT);
    }
}
