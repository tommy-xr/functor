//! `Physics.reset`: a pose and both velocities in one command.

use super::{
    Body, Command, PhysicsCommand, PhysicsScene, Shape, Simulatable, Timeline, TimelineLog, World, FIXED_DT,
};

const TILTED: [f32; 4] = [0.6, 0.0, 0.0, 0.8];
const TEE: [f32; 3] = [4.0, 2.0, -1.0];

fn crate_() -> Body {
    Body::dynamic("crate".to_string(), Shape::Cuboid { extents: [0.4, 0.2, 0.8] })
}

fn floating(body: Body) -> PhysicsScene {
    PhysicsScene::create([0.0; 3], vec![body])
}

fn reset(velocity: [f32; 3], angular_velocity: [f32; 3]) -> PhysicsCommand {
    PhysicsCommand::Reset {
        tag: "crate".to_string(),
        position: TEE,
        rotation: TILTED,
        velocity,
        angular_velocity,
    }
}

fn set(velocity: [f32; 3], angular_velocity: [f32; 3]) -> [PhysicsCommand; 2] {
    let tag = || "crate".to_string();
    [
        PhysicsCommand::SetVelocity { tag: tag(), velocity },
        PhysicsCommand::SetAngularVelocity { tag: tag(), angular_velocity },
    ]
}

fn close(a: &[f32], b: &[f32]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5)
}

/// On the tee, turned as asked, and not moving or spinning.
fn assert_at_rest(w: &World) {
    let (at, turned) = w.body_transform("crate").unwrap();
    assert!(close(&at, &TEE) && close(&turned, &TILTED), "{at:?} {turned:?}");
    assert_eq!(w.body_velocity("crate"), Some([0.0; 3]));
    assert_eq!(w.body_angular_velocity("crate"), Some([0.0; 3]));
}

/// The crate thrown and tumbling, two steps in.
fn tumbling(body: &Body) -> World {
    let mut w = World::new([0.0; 3]);
    w.reconcile(&floating(body.clone()));
    set([3.0, 1.0, 0.0], [5.0, 2.0, 9.0]).map(|c| w.queue_command(c));
    w.step_frame(FIXED_DT);
    w.step_frame(FIXED_DT);
    assert!(w.body_velocity("crate").unwrap()[0] > 2.9);
    w
}

#[test]
fn a_moving_body_is_at_rest_at_the_pose_after_one_step() {
    let mut w = tumbling(&crate_());
    // Pushes queued before the reset go with the old motion.
    w.queue_command(PhysicsCommand::ApplyForce { tag: "crate".to_string(), force: [900.0, 0.0, 0.0] });
    w.queue_command(PhysicsCommand::ApplyImpulse { tag: "crate".to_string(), impulse: [0.0, 9.0, 0.0] });
    w.queue_command(reset([0.0; 3], [0.0; 3]));
    let before = w.body_transform("crate");
    assert_eq!(w.step_frame(0.0), 0);
    assert_eq!(w.body_transform("crate"), before, "nothing applies until a step runs");
    w.step_frame(FIXED_DT);
    for _ in 0..3 {
        assert_at_rest(&w);
        // The unchanged declaration doesn't take it back.
        w.reconcile(&floating(crate_()));
        w.step_frame(FIXED_DT);
    }
    assert!(w.take_command_warnings().is_empty());
}

#[test]
fn it_leaves_at_the_given_velocities_and_later_commands_add() {
    let mut w = tumbling(&crate_().with_mass(2.0));
    w.queue_command(reset([1.0, 0.0, -2.0], [0.0; 3]));
    w.queue_command(PhysicsCommand::ApplyImpulse { tag: "crate".to_string(), impulse: [0.0, 4.0, 0.0] });
    w.step_frame(FIXED_DT);
    assert!(close(&w.body_velocity("crate").unwrap(), &[1.0, 2.0, -2.0]));
    // Gravity-free, so one step along its velocity from the pose.
    let moved = [1.0, 2.0, -2.0].map(|v| v * FIXED_DT);
    let at = w.body_transform("crate").unwrap().0;
    assert!(close(&at, &[TEE[0] + moved[0], TEE[1] + moved[1], TEE[2] + moved[2]]), "{at:?}");
}

/// A ball, so the solver has no reason to turn the spin axis in the step.
#[test]
fn it_leaves_at_the_given_spin() {
    let mut w = tumbling(&Body::dynamic("crate".to_string(), Shape::Sphere { radius: 0.3 }));
    w.queue_command(reset([0.0; 3], [1.0, 3.0, -2.0]));
    w.step_frame(FIXED_DT);
    assert!(close(&w.body_angular_velocity("crate").unwrap(), &[1.0, 3.0, -2.0]));
}

/// Applied after reconcile: a declaration that changes in the same frame (a
/// hot reload, a rebuild) doesn't move the body or hand its motion back.
#[test]
fn it_wins_over_a_declaration_changed_in_the_same_frame() {
    for next in [
        crate_().with_mass(3.0),
        crate_().at([9.0, 9.0, 9.0]).with_velocity([7.0, 0.0, 0.0]),
        Body::dynamic("crate".to_string(), Shape::Sphere { radius: 0.3 }),
    ] {
        let mut w = tumbling(&crate_());
        w.queue_command(reset([0.0; 3], [0.0; 3]));
        w.reconcile(&floating(next));
        w.step_frame(FIXED_DT);
        assert_at_rest(&w);
    }
}

#[test]
fn a_sleeping_body_wakes() {
    let g = [0.0, -9.81, 0.0];
    let floor = Body::fixed("floor".to_string(), Shape::Cuboid { extents: [20.0, 1.0, 20.0] }).at([0.0, -0.5, 0.0]);
    let scene = PhysicsScene::create(g, vec![floor, crate_().at([0.0, 0.2, 0.0])]);
    let mut w = World::new(g);
    w.reconcile(&scene);
    for _ in 0..240 {
        w.step_frame(FIXED_DT);
    }
    assert!(w.is_sleeping("crate"));
    w.queue_command(reset([0.0; 3], [0.0; 3]));
    for _ in 0..10 {
        w.step_frame(FIXED_DT);
    }
    let y = w.body_transform("crate").unwrap().0[1];
    assert!(y < TEE[1] - 0.05 && y > 1.5, "it falls from the pose: {y}");
}

#[test]
fn only_a_dynamic_body_takes_one_and_an_upright_one_never_spins() {
    let cases = [
        (Body::kinematic("crate".to_string(), Shape::Sphere { radius: 0.3 }), "non-dynamic"),
        // Fused into a compound, and not (a sensor).
        (Body::fixed("crate".to_string(), Shape::Sphere { radius: 0.3 }), "non-dynamic"),
        (Body::fixed("crate".to_string(), Shape::Sphere { radius: 0.3 }).as_sensor(), "non-dynamic"),
        (Body::dynamic("other".to_string(), Shape::Sphere { radius: 0.3 }), "unknown tag"),
    ];
    for (body, warning) in cases {
        let mut w = World::new([0.0; 3]);
        w.reconcile(&floating(body.clone()));
        w.queue_command(reset([1.0; 3], [0.0; 3]));
        w.step_frame(FIXED_DT);
        assert_eq!(w.body_transform(&body.tag).unwrap().0, [0.0; 3], "{warning}: all or nothing");
        let warnings = w.take_command_warnings();
        assert!(warnings.len() == 1 && warnings[0].contains(warning), "{warnings:?}");
    }

    let mut w = World::new([0.0; 3]);
    w.reconcile(&floating(crate_().as_upright()));
    w.queue_command(reset([1.0, 0.0, 0.0], [0.0; 3]));
    w.step_frame(FIXED_DT);
    assert!(w.take_command_warnings().is_empty(), "at rest is no spin to refuse");
    w.queue_command(reset([1.0, 0.0, 0.0], [0.0, 4.0, 0.0]));
    w.step_frame(FIXED_DT);
    let (at, turned) = w.body_transform("crate").unwrap();
    assert!(at[0] > TEE[0] && close(&turned, &TILTED), "{at:?} {turned:?}");
    assert_eq!(w.body_angular_velocity("crate"), Some([0.0; 3]));
    assert!(w.take_command_warnings()[0].contains("upright"));
}

/// Every recorded frame around a reset, replayed from any earlier one, is the
/// frame that ran: thrown before it, at the pose with the new motion after.
#[test]
fn every_replayed_frame_is_wholly_before_or_after() {
    const AT: u64 = 20;
    let scene = || PhysicsScene::create([0.0, -9.81, 0.0], vec![crate_().at([0.0, 1.0, 0.0])]);
    let commands = |f: u64| {
        let mut cmds = vec![Command::DeclareScene(scene())];
        if f == 1 {
            cmds.extend(set([6.0, 8.0, 0.0], [3.0, 0.0, 7.0]).map(Command::Apply));
        }
        if f == AT {
            cmds.push(Command::Apply(reset([0.0; 3], [0.0; 3])));
        }
        cmds
    };
    let mut live = World::new([0.0; 3]);
    let mut log = TimelineLog::keyframes(8);
    let mut ends = Vec::new();
    for f in 0..40 {
        let cmds = commands(f);
        log.record(f, &live, &cmds);
        live.step(&cmds);
        let (at, _) = live.body_transform("crate").unwrap();
        let speed = live.body_velocity("crate").unwrap();
        if f > 1 && f < AT {
            assert!(at[0] < 2.5 && speed[0] == 6.0, "frame {f}: {at:?} {speed:?}");
        } else if f >= AT {
            assert!(close(&[at[0], at[2]], &[TEE[0], TEE[2]]), "frame {f}: {at:?}");
            assert!(speed[0] == 0.0 && speed[1] < 0.0, "frame {f}: {speed:?}");
            assert_eq!(live.body_angular_velocity("crate"), Some([0.0; 3]));
        }
        ends.push(Simulatable::snapshot(&live));
    }
    for from in [2, AT - 1, AT, AT + 1, 33] {
        let mut replayed = World::new([0.0; 3]);
        log.seek(from, &mut replayed);
        for (f, cmds) in (from..).zip(log.commands_since(from).to_vec()) {
            replayed.step(&cmds);
            assert!(Simulatable::snapshot(&replayed) == ends[f as usize], "frame {f} from {from}");
        }
    }

    // A queued reset survives an encoded snapshot too.
    live.queue_command(reset([0.5, 0.0, 0.0], [0.0; 3]));
    let mut restored = World::new([0.0; 3]);
    restored.restore(&live.snapshot()).unwrap();
    live.step_frame(FIXED_DT);
    restored.step_frame(FIXED_DT);
    assert!(live.snapshot() == restored.snapshot() && live.body_velocity("crate").unwrap()[0] == 0.5);
}
