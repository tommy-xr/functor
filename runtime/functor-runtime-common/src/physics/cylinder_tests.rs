//! `Shape::Cylinder` (`Physics.cylinder`): a flat-capped cylinder along the
//! body's local Y axis, `2 * half_height` tall.

use super::{Body, PhysicsScene, Shape, SweepFilter, World};

const GRAVITY: [f32; 3] = [0.0, -9.81, 0.0];

fn cylinder(half_height: f32, radius: f32) -> Shape {
    Shape::Cylinder {
        half_height,
        radius,
    }
}

/// A 20 m slab whose top face is y = 0.
fn ground() -> Body {
    Body::fixed("ground".to_string(), Shape::Cuboid { extents: [20.0, 0.2, 20.0] })
        .at([0.0, -0.1, 0.0])
}

fn ball(y: f32) -> Body {
    Body::dynamic("ball".to_string(), Shape::Sphere { radius: 0.25 }).at([0.0, y, 0.0])
}

fn step(w: &mut World, steps: usize) {
    for _ in 0..steps {
        w.step_fixed();
    }
}

fn world(bodies: Vec<Body>) -> World {
    let mut w = World::new(GRAVITY);
    w.reconcile(&PhysicsScene::create(GRAVITY, bodies));
    w
}

fn y_of(w: &World, tag: &str) -> f32 {
    w.body_transform(tag).unwrap().0[1]
}

/// The body's local +Y (the cylinder's axis) in world space, from its unit
/// quaternion `[x, y, z, w]`.
fn axis(q: [f32; 4]) -> [f32; 3] {
    let [x, y, z, w] = q;
    [2.0 * (x * y - w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + w * x)]
}

/// A fixed (fused) cylinder: rays, sweeps and contacts meet its declared
/// geometry, and a ball comes to rest on its flat top at
/// half-height + the ball's radius.
#[test]
fn a_ball_rests_on_a_fixed_cylinders_top() {
    let post = Body::fixed("post".to_string(), cylinder(0.5, 1.0));
    let mut w = world(vec![post.clone(), ball(3.0)]);
    step(&mut w, 240);
    let y = y_of(&w, "ball");
    assert!((y - 0.75).abs() < 0.02, "rests on the top: y={y}");
    assert!(w.body_velocity("ball").unwrap()[1].abs() < 0.05, "at rest");

    // Rays meet the top (y = half-height) and the side (x = radius).
    let down = w.raycast([0.5, 3.0, 0.0], [0.0, -1.0, 0.0], 10.0).unwrap();
    assert_eq!(down.tag, "post");
    assert!((down.position[1] - 0.5).abs() < 1e-4, "{down:?}");
    let side = w.raycast([3.0, 0.0, 0.0], [-1.0, 0.0, 0.0], 10.0).unwrap();
    assert!((side.position[0] - 1.0).abs() < 1e-4, "{side:?}");
    // Round, not square: a diagonal ray meets the side at the radius, not at
    // a box's corner (1, 1).
    let s = std::f32::consts::FRAC_1_SQRT_2;
    let diagonal = w.raycast([3.0, 0.0, 3.0], [-s, 0.0, -s], 10.0).unwrap();
    assert!((diagonal.position[0] - s).abs() < 1e-3, "{diagonal:?}");

    // A swept cylinder stops its half-height above the post's top.
    let hit = w.shape_cast(&cylinder(0.25, 0.1), [0.5, 3.0, 0.0], [0.0, -1.0, 0.0], 10.0, None);
    let hit = hit.expect("the sweep hits the post");
    assert!((hit.distance - 2.25).abs() < 1e-3, "{hit:?}");
    // So does one moved between poses (`Physics.sweep`): 2.25 of a 3 m drop.
    let at = |y| ([0.5, y, 0.0], [0.0, 0.0, 0.0, 1.0]);
    let hit = w.sweep(&cylinder(0.25, 0.1), at(3.0), at(0.0), SweepFilter::Fixed);
    let hit = hit.expect("the sweep hits the post");
    assert_eq!(hit.tag, "post");
    assert!((hit.fraction - 0.75).abs() < 1e-2, "{hit:?}");
}

/// Upright, a cylinder stands on its flat cap; on its side it rests at its
/// radius and rolls about its own axis.
#[test]
fn a_cylinder_stands_on_its_cap_and_rolls_on_its_side() {
    let upright = Body::dynamic("upright".to_string(), cylinder(0.5, 0.3)).at([-5.0, 1.0, 0.0]);
    // Rotated 90° about Z: the axis lies along X, so it rolls along Z.
    let s = std::f32::consts::FRAC_1_SQRT_2;
    let lying = Body::dynamic("lying".to_string(), cylinder(0.5, 0.3))
        .at([5.0, 0.3, 0.0])
        .facing([0.0, 0.0, s, s])
        .with_velocity([0.0, 0.0, 2.0]);
    let mut w = world(vec![ground(), upright, lying]);
    step(&mut w, 60);

    let (at, rot) = w.body_transform("upright").unwrap();
    assert!((at[1] - 0.5).abs() < 0.02, "stands at its half-height: y={}", at[1]);
    assert!(axis(rot)[1] > 0.999, "still upright: {rot:?}");

    let (at, rot) = w.body_transform("lying").unwrap();
    assert!((at[1] - 0.3).abs() < 0.02, "rests at its radius: y={}", at[1]);
    assert!(at[2] > 0.5, "rolled along Z: z={}", at[2]);
    let along = axis(rot);
    assert!(along[0].abs() > 0.999, "axis still along X: {along:?}");
    let spin = w.body_angular_velocity("lying").unwrap();
    assert!(spin[0].abs() > 1.0, "spins about its axis: {spin:?}");
    assert!(spin[1].abs() + spin[2].abs() < 0.1 * spin[0].abs(), "only about it: {spin:?}");
}

/// Re-declaring a cylinder with new dimensions rebuilds its collider, fixed
/// (fused) or dynamic.
#[test]
fn changing_a_cylinders_dimensions_rebuilds_its_collider() {
    let post = |hh| Body::fixed("post".to_string(), cylinder(hh, 1.0)).at([0.0, 0.0, 0.0]);
    let can = |hh| Body::dynamic("can".to_string(), cylinder(hh, 0.3)).at([5.0, 1.0, 0.0]);
    let mut w = world(vec![ground(), post(0.5), can(0.5), ball(3.0)]);
    step(&mut w, 240);
    assert!((y_of(&w, "ball") - 0.75).abs() < 0.02, "on the tall post");
    assert!((y_of(&w, "can") - 0.5).abs() < 0.02, "the tall can stands");

    w.reconcile(&PhysicsScene::create(GRAVITY, vec![ground(), post(0.25), can(0.25), ball(3.0)]));
    step(&mut w, 240);
    let (ball_y, can_y) = (y_of(&w, "ball"), y_of(&w, "can"));
    assert!((ball_y - 0.5).abs() < 0.02, "settles onto the shorter post: y={ball_y}");
    assert!((can_y - 0.25).abs() < 0.02, "the shorter can settles: y={can_y}");
}
