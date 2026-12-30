//! `Scene.line`, `Scene.polyline`, `Scene.ring` and `Scene.arc`: round tubes in
//! world units, as ordinary triangle meshes.

use cgmath::{InnerSpace, Vector3};

use crate::scene3d::MeshData;

const SIDES: u32 = 8;
/// The segments of a whole ring.
const RING_SEGMENTS: f64 = 64.0;

type Ring = [Vector3<f64>; SIDES as usize];

/// A tube through `points`, repeated ones skipped. `None` when there is nothing
/// to draw: fewer than two points, or one that isn't finite.
pub fn polyline(thickness: f64, points: &[[f32; 3]]) -> Option<MeshData> {
    let radius = radius(thickness)?;
    let mut tube = Tube::default();
    let mut path: Vec<Vector3<f64>> = Vec::with_capacity(points.len());
    for point in points {
        let point = Vector3::from(*point).cast().unwrap();
        // Nearer than this, the way between two points is only noise.
        if !path.last().is_some_and(|last| (point - last).magnitude() <= thickness * 1e-3) {
            path.push(point);
        }
    }
    tube.sweep(&path, radius);
    tube.finish()
}

/// A circle of `radius` around the origin in the XZ plane, `sweep` radians of it
/// from +Z towards +X (a negative one towards -X). A whole turn or more is a
/// closed ring. `None` when there is nothing to draw.
pub fn arc(thickness: f64, radius: f64, sweep: f64) -> Option<MeshData> {
    let thin = self::radius(thickness)?;
    if !(radius > 0.0 && radius.is_finite() && sweep != 0.0 && sweep.is_finite()) {
        return None;
    }
    // An angle from f32 degrees is a hair off, here and in the segments.
    let turn = std::f64::consts::TAU;
    let closed = sweep.abs() > turn - 1e-5;
    let sweep = sweep.clamp(-turn, turn);
    let segments = (RING_SEGMENTS * sweep.abs() / turn - 1e-4).ceil().max(1.0) as u32;
    let mut tube = Tube::default();
    let rings: Vec<u32> = (0..if closed { segments } else { segments + 1 })
        .map(|i| {
            let (sin, cos) = (sweep * i as f64 / segments as f64).sin_cos();
            let out = Vector3::new(sin, 0.0, cos);
            tube.ring(ring(out * radius, out * thin, Vector3::new(0.0, -thin * sweep.signum(), 0.0)))
        })
        .collect();
    rings.windows(2).for_each(|pair| tube.side(pair[0], pair[1]));
    let (first, last) = (rings[0], rings[rings.len() - 1]);
    if closed {
        tube.side(last, first);
    } else {
        tube.caps(first, last);
    }
    tube.finish()
}

fn radius(thickness: f64) -> Option<f64> {
    (thickness > 0.0 && thickness.is_finite()).then_some(thickness / 2.0)
}

/// A cross-section around `centre`, counter-clockwise about `x` × `y`.
fn ring(centre: Vector3<f64>, x: Vector3<f64>, y: Vector3<f64>) -> Ring {
    std::array::from_fn(|i| {
        let (sin, cos) = (std::f64::consts::TAU * i as f64 / SIDES as f64).sin_cos();
        centre + x * cos + y * sin
    })
}

/// The cross-section of a tube along the unit vector `along`.
fn ring_across(centre: Vector3<f64>, along: Vector3<f64>, radius: f64) -> Ring {
    let up = if along.y.abs() < 0.99 { Vector3::unit_y() } else { Vector3::unit_x() };
    let x = along.cross(up).normalize();
    ring(centre, x * radius, along.cross(x) * radius)
}

#[derive(Default)]
struct Tube {
    positions: Vec<[f32; 3]>,
    triangles: Vec<[u32; 3]>,
}

impl Tube {
    fn sweep(&mut self, path: &[Vector3<f64>], radius: f64) {
        if path.len() < 2 {
            return;
        }
        let along: Vec<_> = path.windows(2).map(|ends| (ends[1] - ends[0]).normalize()).collect();
        let mut start = ring_across(path[0], along[0], radius);
        let mut first = self.ring(start);
        let mut last = first;
        for (i, &to) in along.iter().enumerate() {
            let at = path[i + 1];
            let next = along.get(i + 1);
            // Mitred: the sides run on to the plane halfway round the corner.
            // Past 120° the point would grow long, so there the tube ends in two
            // square ends that overlap, each half a thickness past the corner.
            let mitre = next.filter(|next| to.dot(**next) >= -0.5);
            let (centre, facing) = match (mitre, next) {
                (Some(next), _) => (at, to + next),
                (None, Some(_)) => (at + to * radius, to),
                (None, None) => (at, to),
            };
            start = start.map(|side| side + to * ((centre - side).dot(facing) / to.dot(facing)));
            let end = self.ring(start);
            self.side(last, end);
            last = end;
            if mitre.is_none() {
                self.caps(first, last);
                if let Some(&next) = next {
                    start = ring_across(at - next * radius, next, radius);
                    first = self.ring(start);
                    last = first;
                }
            }
        }
    }

    /// Add a cross-section; returns its first vertex.
    fn ring(&mut self, ring: Ring) -> u32 {
        let first = self.positions.len() as u32;
        self.positions.extend(ring.map(|p| [p.x as f32, p.y as f32, p.z as f32]));
        first
    }

    fn side(&mut self, from: u32, to: u32) {
        for i in 0..SIDES {
            let j = (i + 1) % SIDES;
            self.triangles.extend([[from + i, from + j, to + i], [from + j, to + j, to + i]]);
        }
    }

    fn caps(&mut self, first: u32, last: u32) {
        for i in 1..SIDES - 1 {
            self.triangles.extend([[first, first + i + 1, first + i], [last, last + i, last + i + 1]]);
        }
    }

    fn finish(self) -> Option<MeshData> {
        // A point that isn't, or a side past the end of f32's range.
        let finite = self.positions.iter().flatten().all(|x| x.is_finite());
        (finite && !self.triangles.is_empty())
            .then_some(MeshData { positions: self.positions, triangles: self.triangles })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RIGHT: [[f32; 3]; 3] = [[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [4.0, 0.0, 3.0]];

    fn solid(mesh: &MeshData) -> functor_solid::Mesh {
        functor_solid::Mesh {
            vertices: mesh.positions.iter().map(|p| p.map(f64::from)).collect(),
            triangles: mesh.triangles.clone(),
        }
    }

    /// Positive only when the triangles face out.
    fn volume(mesh: &MeshData) -> f64 {
        solid(mesh).volume()
    }

    fn closed(mesh: &MeshData) -> bool {
        solid(mesh).non_manifold_edges() == 0
    }

    /// The area of the cross-section, an octagon.
    fn area(thickness: f64) -> f64 {
        4.0 * (thickness / 2.0).powi(2) * (std::f64::consts::TAU / 8.0).sin()
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-4 * b.abs().max(1.0)
    }

    fn distance_to_segment(p: [f32; 3], a: [f32; 3], b: [f32; 3]) -> f32 {
        let (p, a, b) = (Vector3::from(p), Vector3::from(a), Vector3::from(b));
        let t = ((p - a).dot(b - a) / (b - a).magnitude2()).clamp(0.0, 1.0);
        (p - a - (b - a) * t).magnitude()
    }

    #[test]
    fn a_line_is_a_closed_tube_of_its_thickness() {
        // Along each axis, and both ways: a vertical one has no "up" to use.
        for to in [[5.0, 0.0, 0.0], [0.0, 5.0, 0.0], [0.0, -5.0, 0.0], [0.0, 0.0, 5.0], [3.0, 4.0, 0.0]] {
            let mesh = polyline(0.5, &[[0.0; 3], to]).unwrap();
            assert!(closed(&mesh), "{to:?}");
            assert!(near(volume(&mesh), 5.0 * area(0.5)), "{to:?}: {}", volume(&mesh));
            for p in &mesh.positions {
                assert!((distance_to_segment(*p, [0.0; 3], to) - 0.25).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn a_corner_is_mitred_without_a_gap_or_a_pinch() {
        let mesh = polyline(0.5, &RIGHT).unwrap();
        assert!(closed(&mesh));
        // What the mitre adds outside the corner it takes from the inside.
        assert!(near(volume(&mesh), 7.0 * area(0.5)));
        let reach = mesh.positions.iter().map(|p| p[0]).fold(f32::MIN, f32::max);
        assert!((reach - 4.25).abs() < 1e-5, "square on the outside: {reach}");
        // Every point of it lies on both tubes' sides, so neither is thinned.
        assert_eq!(mesh.positions.len(), 3 * SIDES as usize);
    }

    #[test]
    fn a_sharp_turn_does_not_spike() {
        for back in [[0.0, 0.0, 0.0], [0.0, 0.0, 0.5], [1.0, 0.0, -0.1]] {
            let path = [[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], back];
            let mesh = polyline(0.5, &path).unwrap();
            assert!(closed(&mesh));
            let reach = mesh.positions.iter().map(|p| p[0]).fold(f32::MIN, f32::max);
            assert!((4.24..4.3).contains(&reach), "{back:?}: {reach}");
        }
        // The longest mitre is twice the radius.
        let turn = 119.0_f32.to_radians();
        let tip = [4.0 + 4.0 * turn.cos(), 0.0, 4.0 * turn.sin()];
        let mesh = polyline(0.5, &[[0.0; 3], [4.0, 0.0, 0.0], tip]).unwrap();
        for p in &mesh.positions {
            let away = distance_to_segment(*p, [0.0; 3], [4.0, 0.0, 0.0]).min(distance_to_segment(*p, [4.0, 0.0, 0.0], tip));
            assert!(away < 0.5, "{away}");
        }
    }

    #[test]
    fn repeated_points_change_nothing() {
        let [a, b, c] = RIGHT;
        let near = [4.0, 1e-5, 0.0];
        assert_eq!(polyline(0.5, &[a, a, b, near, b, c, c]), polyline(0.5, &RIGHT));
    }

    #[test]
    fn nothing_to_draw_is_none() {
        let a = [1.0, 2.0, 3.0];
        for points in [&[][..], &[a], &[a, a, a]] {
            assert_eq!(polyline(0.5, points), None);
        }
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            for points in [[[bad, 0.0, 0.0], a, [0.0; 3]], [a, [0.0, bad, 0.0], [0.0; 3]], [a, [0.0; 3], [0.0, 0.0, bad]]] {
                assert_eq!(polyline(0.5, &points), None);
            }
        }
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(polyline(bad, &RIGHT), None);
            assert_eq!(arc(bad, 1.0, 1.0), None);
            assert_eq!(arc(0.1, bad, 1.0), None);
        }
        for sweep in [0.0, f64::NAN, f64::INFINITY] {
            assert_eq!(arc(0.1, 1.0, sweep), None);
        }
        let far = [f32::MAX, 0.0, 0.0];
        assert_eq!(polyline(1e38, &[[0.0; 3], far, [0.0; 3]]), None, "its square end is past f32");
        assert!(polyline(1.0, &[[f32::MIN, 0.0, 0.0], far]).is_some());
    }

    #[test]
    fn a_ring_is_closed_around_the_origin_in_xz() {
        for sweep in [360.0_f32.to_radians() as f64, 1000.0, -1000.0] {
            let mesh = arc(0.2, 3.0, sweep).unwrap();
            assert!(closed(&mesh));
            assert_eq!(mesh.positions.len() as f64, RING_SEGMENTS * SIDES as f64, "no doubled end");
            // Pappus, less the bit the chords cut off.
            let whole = std::f64::consts::TAU * 3.0 * area(0.2);
            assert!((0.99..1.0).contains(&(volume(&mesh) / whole)), "{}", volume(&mesh) / whole);
            for [x, y, z] in &mesh.positions {
                assert!(((x.hypot(*z) - 3.0).hypot(*y) - 0.1).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn an_arc_runs_from_z_towards_x() {
        let quarter = std::f64::consts::FRAC_PI_2;
        for (sweep, side) in [(quarter, 1.0), (-quarter, -1.0)] {
            let mesh = arc(0.2, 3.0, sweep).unwrap();
            assert!(closed(&mesh) && volume(&mesh) > 0.0);
            let centre = |ring: &[[f32; 3]]| {
                ring.iter().fold([0.0; 3], |sum, p| [0, 1, 2].map(|i| sum[i] + p[i] / SIDES as f32))
            };
            let (first, last) = (&mesh.positions[..SIDES as usize], &mesh.positions[mesh.positions.len() - SIDES as usize..]);
            for (at, want) in [(centre(first), [0.0, 0.0, 3.0]), (centre(last), [3.0 * side, 0.0, 0.0])] {
                assert!((0..3).all(|i| (at[i] - want[i]).abs() < 1e-5), "{at:?}");
            }
        }
        assert!(closed(&arc(0.2, 3.0, 1e-3).unwrap()));
    }

    #[test]
    fn a_thick_ring_closes_its_hole_but_still_draws() {
        // A range growing from 0 passes through these.
        for radius in [1e-3, 0.25, 0.5] {
            let mesh = arc(1.0, radius, 7.0).unwrap();
            let reach = mesh.positions.iter().map(|p| p[0].hypot(p[2])).fold(0.0, f32::max);
            assert!(near(reach as f64, radius + 0.5), "{radius}: {reach}");
        }
    }

    #[test]
    fn a_loop_closed_along_a_side_has_no_overlap() {
        let path = [[2.0, 0.0, 0.0], [4.0, 0.0, 0.0], [4.0, 0.0, 4.0], [0.0, 0.0, 4.0], [0.0; 3], [2.0, 0.0, 0.0]];
        let mesh = polyline(0.5, &path).unwrap();
        // The perimeter's volume exactly: nothing doubled, nothing missing.
        assert!(near(volume(&mesh), 16.0 * area(0.5)));
        let end = mesh.positions.len() - SIDES as usize;
        for p in &mesh.positions[..SIDES as usize] {
            assert!(mesh.positions[end..].iter().any(|q| (0..3).all(|i| (p[i] - q[i]).abs() < 1e-5)));
        }
    }
}
