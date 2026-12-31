//! `Frame.withPortal`: another frame seen through an opening in this one.
//!
//! The other frame draws straight into the main pass, over the main scene's
//! solid surfaces: the opening is stencilled where none stands in front of it
//! and filled with that frame's background, its scene drawn there, and the
//! opening's own depth written over the result, so the main scene's sky gradient
//! and blended surfaces, which follow, are hidden behind it. Nothing is resampled,
//! so each eye of a stereo pair sees true depth through it at full resolution.

use std::borrow::Cow;

use cgmath::{InnerSpace, Matrix, Matrix3, Matrix4, Rad, SquareMatrix, Transform, Vector3, Vector4};
use glow::HasContext;
use serde::{Deserialize, Serialize};

use crate::cells::{flat_convex, inside_edges, intersect, Rect, FULL, TOLERANCE};
use crate::gpu_counters::gpu_counters;
use crate::shader::{Shader, ShaderType};
use crate::shader_program::{ShaderProgram, UniformLocation};
use crate::{Camera, Frame};

/// A flat, convex opening, seen from the side its corners run
/// counter-clockwise on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Vec<[f32; 3]>", into = "Vec<[f32; 3]>")]
pub struct Opening {
    corners: Vec<[f32; 3]>,
    normal: [f32; 3],
}

impl TryFrom<Vec<[f32; 3]>> for Opening {
    type Error = String;
    fn try_from(corners: Vec<[f32; 3]>) -> Result<Opening, String> {
        Opening::new(corners)
    }
}

impl From<Opening> for Vec<[f32; 3]> {
    fn from(opening: Opening) -> Self {
        opening.corners
    }
}

/// How far (m) a corner may miss its place in the other opening.
const SAME: f64 = 0.01;

fn wide(p: [f32; 3]) -> Vector3<f64> {
    Vector3::from(p.map(f64::from))
}

/// `frame` (its own scene, lights, fog and sky) seen through `opening`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PortalPass {
    pub opening: Opening,
    /// The same opening in `frame`'s coordinates (`Frame.withPortalTo`); `None`
    /// where it is `opening`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub there: Option<Opening>,
    pub frame: Frame,
}

impl Opening {
    pub fn new(corners: Vec<[f32; 3]>) -> Result<Opening, String> {
        let normal = flat_convex(&corners)?.into();
        Ok(Opening { corners, normal })
    }

    /// The same opening, seen from its other side.
    pub fn reversed(&self) -> Opening {
        Opening {
            corners: self.corners.iter().rev().copied().collect(),
            normal: self.normal.map(|n| -n),
        }
    }

    /// What moves `there` onto this opening, corner for corner; an error unless
    /// it has the same shape.
    pub fn from_there(&self, there: &Opening) -> Result<Matrix4<f32>, String> {
        let (moved, miss) = self.fit(there);
        (self.corners.len() == there.corners.len() && miss <= SAME)
            .then_some(moved)
            .ok_or_else(|| "isn't the same shape there, corner for corner".to_string())
    }

    /// What brings the corners of `there` closest to this opening's, and how far
    /// (m) the worst still misses. No corner counts more than another, so the two
    /// swapped or `reversed` fit as well. From their middles, in `f64`: far from
    /// the origin an `f32` rounds the miss away.
    pub fn fit(&self, there: &Opening) -> (Matrix4<f32>, f64) {
        let ((middle, axes), (there_middle, there_axes)) = (self.axes(), there.axes());
        let within = |axes: Matrix3<f64>, middle: Vector3<f64>, c: &[f32; 3]| axes.transpose() * (wide(*c) - middle);
        let pairs: Vec<_> = self.corners.iter().zip(&there.corners)
            .map(|(here, there)| (within(axes, middle, here), within(there_axes, there_middle, there)))
            .collect();
        // The turn in its plane that brings them closest together.
        let (sin, cos) = pairs.iter().fold((0.0, 0.0), |(sin, cos), (h, t)| {
            (sin + t.x * h.y - t.y * h.x, cos + t.x * h.x + t.y * h.y)
        });
        let turn = Matrix3::from_angle_z(Rad(f64::atan2(sin, cos)));
        let miss = pairs.iter().map(|(h, t)| (h - turn * t).magnitude()).fold(0.0, f64::max);
        let turned = axes * turn * there_axes.transpose();
        let mut moved = Matrix4::from(turned);
        moved.w = (middle - turned * there_middle).extend(1.0);
        (moved.cast().expect("finite"), miss)
    }

    /// The middle of its corners, and axes there: two in its plane and its normal.
    fn axes(&self) -> (Vector3<f64>, Matrix3<f64>) {
        let middle = self.corners.iter().map(|&c| wide(c)).sum::<Vector3<f64>>() / self.corners.len() as f64;
        let normal = wide(self.normal).normalize();
        let off = if normal.x.abs() < 0.9 { Vector3::unit_x() } else { Vector3::unit_y() };
        let along = normal.cross(off).normalize();
        (middle, Matrix3::from_cols(along, normal.cross(along), normal))
    }

    /// How far `p` stands in front of the opening's plane (negative: behind).
    pub fn distance(&self, p: Vector3<f32>) -> f32 {
        Vector3::from(self.normal).dot(p - Vector3::from(self.corners[0]))
    }

    /// How far along the way from `a` to `b` (0..1) it passes through, front to
    /// back. On the plane is both before it and through it: a game may count
    /// either way, and its other eye still has to follow.
    pub fn crossed(&self, a: Vector3<f32>, b: Vector3<f32>) -> Option<f32> {
        let (from, to) = (self.distance(a), self.distance(b));
        if from < 0.0 || to > 0.0 || from == to {
            return None;
        }
        let along = from / (from - to);
        inside_edges(&self.corners, self.normal.into(), a + (b - a) * along).then_some(along)
    }

    /// The clip-space triangles of the opening's part beyond `outer`, the one
    /// it is seen through; empty when that is out of view. What is nearer than
    /// the near plane is kept, flattened onto that plane: clipped away, an eye
    /// stepping through would see past the opening's rim.
    fn triangles(
        &self,
        view_projection: &Matrix4<f32>,
        outer: Option<&Opening>,
    ) -> Vec<Vector4<f32>> {
        const W_MIN: f32 = 1e-5;
        let corners: Vec<Vector4<f32>> =
            self.corners.iter().map(|&p| Vector3::from(p).extend(1.0)).collect();
        let corners = match outer {
            // One in the same plane isn't beyond it, to the tolerance
            // `flat_convex` allows a corner.
            Some(outer) if corners.iter().all(|p| outer.distance(p.truncate()) > -TOLERANCE) => vec![],
            Some(outer) => clip(&corners, |p| -outer.distance(p.truncate())),
            None => corners,
        };
        let ring: Vec<Vector4<f32>> = corners.iter().map(|p| view_projection * p).collect();
        // In front of the eye, and inside the four side planes.
        let mut ring = clip(&ring, |c| c.w - W_MIN);
        for side in [
            |c: Vector4<f32>| c.w + c.x,
            |c: Vector4<f32>| c.w - c.x,
            |c: Vector4<f32>| c.w + c.y,
            |c: Vector4<f32>| c.w - c.y,
        ] {
            ring = clip(&ring, side);
        }
        let far = clip(&ring, |c| c.z + c.w);
        let near = clip(&ring, |c| -c.z - c.w)
            .into_iter()
            .map(|c| Vector4::new(c.x, c.y, -c.w, c.w))
            .collect::<Vec<_>>();
        [far, near]
            .iter()
            .flat_map(|ring| {
                (2..ring.len()).flat_map(move |i| [ring[0], ring[i - 1], ring[i]])
            })
            .collect()
    }

    /// `projection` with its near plane moved onto the opening, so nothing on
    /// the eye's side of it draws (Lengyel's oblique near plane; x, y and w
    /// are unchanged). As is for a projection with no eye point, and for an
    /// eye within `MIN_NEAR`: a nearer plane leaves too little depth
    /// precision far off (at 1 cm, 24 bits still tell 1.5 cm apart at 50 m).
    fn clipped(
        &self,
        projection: &Matrix4<f32>,
        view: &Matrix4<f32>,
        eye: Vector3<f32>,
    ) -> Matrix4<f32> {
        const MIN_NEAR: f32 = 0.01;
        if projection.w.w != 0.0 || self.distance(eye) <= MIN_NEAR {
            return *projection;
        }
        let (Some(view_inverse), Some(inverse)) = (view.invert(), projection.invert()) else {
            return *projection;
        };
        // The plane facing away from the eye, in view space: ≥ 0 beyond it.
        let normal = -Vector3::from(self.normal);
        let world = normal.extend(-normal.dot(self.corners[0].into()));
        let plane = view_inverse.transpose() * world;
        // The view-space corner of the frustum farthest beyond it stays inside.
        let clip_plane = inverse.transpose() * plane;
        let corner = inverse
            * Vector4::new(
                clip_plane.x.signum(),
                clip_plane.y.signum(),
                1.0,
                1.0,
            );
        let row = plane * (2.0 / cgmath::dot(plane, corner)) - projection.row(3);
        let mut clipped = *projection;
        clipped.x.z = row.x;
        clipped.y.z = row.y;
        clipped.z.z = row.z;
        clipped.w.z = row.w;
        clipped
    }
}

/// The part of the convex `ring` where `side` ≥ 0 (Sutherland–Hodgman).
fn clip(ring: &[Vector4<f32>], side: impl Fn(Vector4<f32>) -> f32) -> Vec<Vector4<f32>> {
    let mut kept = Vec::with_capacity(ring.len() + 1);
    for (i, &a) in ring.iter().enumerate() {
        let b = ring[(i + 1) % ring.len()];
        let (da, db) = (side(a), side(b));
        if da >= 0.0 {
            kept.push(a);
        }
        if (da >= 0.0) != (db >= 0.0) {
            kept.push(a + (b - a) * (da / (da - db)));
        }
    }
    kept
}

/// A frame, and the opening it is seen through: where it is in the frame it
/// is seen from, and `there`, in this one, if that is elsewhere.
pub(crate) struct Seen<'a> {
    opening: Cow<'a, Opening>,
    there: Option<Cow<'a, Opening>>,
    frame: &'a Frame,
}

/// A camera's place in another frame: `moved` takes that frame's coordinates
/// to the main frame's (`None`: they are the same).
#[derive(Clone, Copy, Default)]
pub(crate) struct Place {
    pub moved: Option<Matrix4<f32>>,
}

impl Place {
    /// The place beyond a portal seen from here.
    fn beyond(self, opening: &Opening, there: Option<&Opening>) -> Place {
        let Some(there) = there else { return self };
        let (step, _) = opening.fit(there);
        Place { moved: Some(self.moved.map_or(step, |moved| moved * step)) }
    }

    /// The main frame's `p`, in this frame's coordinates.
    fn point(&self, p: Vector3<f32>) -> Vector3<f32> {
        let back = self.moved.and_then(|m| m.invert());
        back.map_or(p, |back| (back * p.extend(1.0)).truncate())
    }

    /// What of the headset's own room draws here: it is in the main frame's
    /// coordinates, so none of it elsewhere.
    pub fn room<T>(&self, room: Option<T>) -> Option<T> {
        room.filter(|_| self.moved.is_none())
    }

    /// The main frame's view projections, from this frame's coordinates.
    pub fn view_projections(&self, main: &[Matrix4<f32>]) -> Vec<Matrix4<f32>> {
        main.iter().map(|p| self.moved.map_or(*p, |moved| p * moved)).collect()
    }

    /// The main frame's `camera`, in this frame's coordinates.
    pub fn camera(&self, camera: &Camera) -> Camera {
        let Some(back) = self.moved.and_then(|m| m.invert()) else {
            return camera.clone();
        };
        let point = |p: [f32; 3]| back.transform_point(p.into()).into();
        Camera {
            eye: point(camera.eye),
            target: point(camera.target),
            up: back.transform_vector(camera.up.into()).into(),
            ..camera.clone()
        }
    }
}

/// `frame`'s portals an eye is on the seeing side of.
fn facing(frame: &Frame, eye: Vector3<f32>) -> impl Iterator<Item = Seen<'_>> {
    frame
        .portals
        .iter()
        .filter(move |p| p.opening.distance(eye) > 0.0)
        .map(|p| Seen {
            opening: Cow::Borrowed(&p.opening),
            there: p.there.as_ref().map(Cow::Borrowed),
            frame: &p.frame,
        })
}

/// What one eye draws: the frame it is in, and the ones it sees through openings.
pub(crate) struct Views<'a> {
    pub inside: &'a Frame,
    pub place: Place,
    pub through: Vec<Seen<'a>>,
}

impl Frame {
    /// Picks and overlays must follow the same eye through a portal as the main pass.
    pub fn close_up_at(&self, eye: [f32; 3]) -> Option<&crate::close_up::CloseUp> {
        let inside = crossed_portal(self, eye).map_or(self, |portal| &portal.frame);
        inside.close_up.as_deref()
    }
}

fn crossed_portal(frame: &Frame, eye: [f32; 3]) -> Option<&PortalPass> {
    let from = frame.portals_from.unwrap_or(frame.camera.eye);
    let (from, eye) = (Vector3::from(from), Vector3::from(eye));
    frame
        .portals
        .iter()
        .filter_map(|p| Some((p.opening.crossed(from, eye)?, p)))
        .min_by(|(a, _), (b, _)| a.total_cmp(b))
        .map(|(_, portal)| portal)
}

impl<'a> Views<'a> {
    /// `frame` is the space the player was in at `portals_from`. An eye gone
    /// from there through a portal is in the portal's frame already, and sees
    /// this one back through the opening (one eye of a stereo pair goes first).
    pub fn of(frame: &'a Frame, eye: [f32; 3]) -> Views<'a> {
        let first = crossed_portal(frame, eye);
        match first {
            Some(portal) => {
                let place = Place::default().beyond(&portal.opening, portal.there.as_ref());
                let eye = place.point(eye.into());
                let back = Seen {
                    opening: Cow::Owned(portal.there.as_ref().unwrap_or(&portal.opening).reversed()),
                    there: portal.there.as_ref().map(|_| Cow::Owned(portal.opening.reversed())),
                    frame,
                };
                Views {
                    inside: &portal.frame,
                    place,
                    through: std::iter::once(back).chain(facing(&portal.frame, eye)).collect(),
                }
            }
            None => Views {
                inside: frame,
                place: Place::default(),
                through: facing(frame, eye.into()).collect(),
            },
        }
    }
}

const VERTEX: &str = r#"
layout (location = 0) in vec4 clipPosition;
uniform float far;
void main() {
    gl_Position = vec4(clipPosition.xy, mix(clipPosition.z, clipPosition.w, far), clipPosition.w);
}
"#;

const FRAGMENT: &str = r#"
precision mediump float;
uniform vec3 color;
out vec4 fragColor;
void main() {
    fragColor = vec4(color, 1.0);
}
"#;

/// Draws openings into the stencil and depth buffers.
pub(crate) struct PortalMask {
    program: ShaderProgram,
    far: UniformLocation,
    color: UniformLocation,
    vao: glow::VertexArray,
    vbo: glow::Buffer,
}

impl PortalMask {
    pub fn new(gl: &glow::Context, shader_version: &str) -> PortalMask {
        let vertex = Shader::build(gl, ShaderType::Vertex, VERTEX, shader_version);
        let fragment = Shader::build(gl, ShaderType::Fragment, FRAGMENT, shader_version);
        let program = ShaderProgram::link(gl, &vertex, &fragment);
        unsafe {
            let vao = gl.create_vertex_array().expect("portal mask: create vao");
            gpu_counters().vao_created();
            let vbo = gl.create_buffer().expect("portal mask: create vbo");
            gpu_counters().buffer_created();
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            gl.vertex_attrib_pointer_f32(0, 4, glow::FLOAT, false, 0, 0);
            gl.enable_vertex_attrib_array(0);
            gl.bind_vertex_array(None);
            PortalMask {
                far: program.get_uniform_location(gl, "far"),
                color: program.get_uniform_location(gl, "color"),
                program,
                vao,
                vbo,
            }
        }
    }

    /// Draw what one eye sees through `openings`, and through the openings in
    /// those frames, which go before the scene that stands around them.
    ///
    /// The stencil counts how many openings deep a pixel is. Each opening
    /// counts its own pixels up, and back down once its frame is drawn and its
    /// own depth written there, so its siblings test against that depth.
    pub fn draw(&self, gl: &glow::Context, eye: &Eye, openings: &[Seen]) {
        self.draw_within(gl, eye, eye.place, openings, None, eye.projection, FULL, 0);
    }

    /// `openings` in the frame at `place`, seen through `outer`, `depth`
    /// openings deep: they are in its scene, so they take its `projection`.
    #[allow(clippy::too_many_arguments)]
    fn draw_within(
        &self,
        gl: &glow::Context,
        eye: &Eye,
        place: Place,
        openings: &[Seen],
        outer: Option<&Opening>,
        projection: &Matrix4<f32>,
        within: Rect,
        depth: i32,
    ) {
        // The stencil's eight bits.
        if depth == 255 {
            return;
        }
        let camera = place.camera(eye.camera);
        let view = camera.view_matrix();
        // Last to first: at equal depth the later drawn shows, over a wall in
        // the opening's own plane too, and the first given is to win.
        for Seen { opening, there, frame: seen } in openings.iter().rev() {
            let triangles = opening.triangles(&(projection * view), outer);
            let Some(bounds) = bounds(&triangles).and_then(|b| intersect(b, within)) else {
                continue;
            };
            unsafe {
                gl.enable(glow::STENCIL_TEST);
                // Mark and paint where no nearer opening already is.
                gl.stencil_func(glow::EQUAL, depth, 0xff);
                gl.stencil_op(glow::KEEP, glow::KEEP, glow::INCR);
                gl.depth_func(glow::LEQUAL);
                gl.depth_mask(false);
                self.program.use_program(gl);
                self.program
                    .set_uniform_vec3(gl, &self.color, &(eye.background)(seen).into());
                self.fill(gl, &triangles, false);
                // From here on only there. A farther opening may have left its
                // depth: start from the far plane.
                gl.stencil_func(glow::EQUAL, depth + 1, 0xff);
                gl.stencil_op(glow::KEEP, glow::KEEP, glow::KEEP);
                gl.color_mask(false, false, false, false);
                gl.depth_mask(true);
                gl.depth_func(glow::ALWAYS);
                self.fill(gl, &triangles, true);
                gl.color_mask(true, true, true, true);
                gl.depth_func(glow::LESS);
            }
            let clipped = opening.clipped(eye.projection, &view, camera.eye.into());
            let beyond = place.beyond(opening, there.as_deref());
            let deeper: Vec<Seen> = facing(seen, beyond.point(eye.camera.eye.into())).collect();
            let outer = there.as_deref().unwrap_or(opening);
            self.draw_within(gl, eye, beyond, &deeper, Some(outer), &clipped, bounds, depth + 1);
            unsafe {
                gl.enable(glow::STENCIL_TEST);
                gl.stencil_func(glow::EQUAL, depth + 1, 0xff);
                gl.stencil_op(glow::KEEP, glow::KEEP, glow::KEEP);
            }
            (eye.scene)(seen, beyond, &clipped);
            unsafe {
                gl.stencil_op(glow::KEEP, glow::KEEP, glow::DECR);
                gl.color_mask(false, false, false, false);
                gl.depth_func(glow::ALWAYS);
                self.fill(gl, &triangles, false);
                gl.color_mask(true, true, true, true);
                gl.depth_func(glow::LESS);
                gl.disable(glow::STENCIL_TEST);
            }
        }
    }

    /// Draw `triangles` at their own depth, or at the far plane's.
    fn fill(&self, gl: &glow::Context, triangles: &[Vector4<f32>], far: bool) {
        let bytes = crate::terrain_renderer::slice_bytes(triangles);
        unsafe {
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STREAM_DRAW);
            gpu_counters().uploaded(bytes.len());
            self.program.use_program(gl);
            self.program.set_uniform_1f(gl, &self.far, if far { 1.0 } else { 0.0 });
            gl.bind_vertex_array(Some(self.vao));
            gl.draw_arrays(glow::TRIANGLES, 0, triangles.len() as i32);
            gl.bind_vertex_array(None);
        }
    }
}

/// The eye openings are drawn for (`camera` in the main frame, the eye itself
/// at `place`), and how to draw a frame's background and its scene (given its
/// place and the projection clipped to its opening).
pub(crate) struct Eye<'a> {
    pub projection: &'a Matrix4<f32>,
    pub camera: &'a Camera,
    pub place: Place,
    pub background: &'a dyn Fn(&Frame) -> [f32; 3],
    pub scene: &'a dyn Fn(&Frame, Place, &Matrix4<f32>),
}

/// The part of the screen `triangles` lie in: an opening clear of the one it is
/// seen through costs nothing.
fn bounds(triangles: &[Vector4<f32>]) -> Option<Rect> {
    let mut points = triangles.iter().map(|c| [c.x / c.w, c.y / c.w]);
    let [x, y] = points.next()?;
    Some(points.fold([x, y, x, y], |b, [x, y]| {
        [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)]
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Scene3D;

    const NEAR: f32 = 0.1;

    /// A 1 m wide, 2 m high doorway at z = 0, seen from z > 0.
    fn door() -> Opening {
        Opening::new(vec![
            [-0.5, 0.0, 0.0],
            [0.5, 0.0, 0.0],
            [0.5, 2.0, 0.0],
            [-0.5, 2.0, 0.0],
        ])
        .unwrap()
    }

    fn p(x: f32, y: f32, z: f32) -> Vector3<f32> {
        Vector3::new(x, y, z)
    }

    fn camera(eye: [f32; 3], target: [f32; 3]) -> (Matrix4<f32>, Matrix4<f32>) {
        let view = Matrix4::look_at_rh(
            eye.into(),
            target.into(),
            Vector3::new(0.0, 1.0, 0.0),
        );
        (cgmath::perspective(cgmath::Deg(90.0), 1.0, NEAR, 1000.0), view)
    }

    #[test]
    fn an_opening_must_be_flat_convex_and_have_area() {
        let error = |corners: &[[f32; 3]]| Opening::new(corners.to_vec()).unwrap_err();
        assert!(error(&[[0.0; 3], [1.0, 0.0, 0.0]]).contains("3 or more"));
        assert!(error(&[[0.0; 3], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]]).contains("no area"));
        let bent = [[0.0; 3], [1.0, 0.0, 0.0], [1.0, 1.0, 0.3], [0.0, 1.0, 0.0]];
        assert!(error(&bent).contains("isn't flat"));
        let dart = [[0.0; 3], [2.0, 0.0, 0.0], [0.5, 0.5, 0.0], [0.0, 2.0, 0.0]];
        assert!(error(&dart).contains("isn't convex"));
    }

    #[test]
    fn it_is_crossed_only_front_to_back_and_inside_its_edges() {
        let door = door();
        let crossed = |x: f32, from: f32, to: f32| door.crossed(p(x, 1.0, from), p(x, 1.0, to));
        assert_eq!(crossed(0.0, 0.1, -0.3), Some(0.25));
        assert_eq!(crossed(0.0, -0.1, 0.1), None);
        assert_eq!(crossed(0.0, 0.2, 0.1), None);
        assert_eq!(crossed(0.8, 0.1, -0.1), None);
        // From on the plane, but not staying there.
        assert_eq!(crossed(0.0, 0.0, -0.1), Some(0.0));
        assert_eq!(crossed(0.0, 0.0, 0.0), None);
        assert!(door
            .reversed()
            .crossed(p(0.0, 1.0, -0.1), p(0.0, 1.0, 0.1))
            .is_some());
    }

    #[test]
    fn the_clipped_projection_drops_what_is_before_the_opening_and_moves_nothing() {
        let door = door();
        for (eye, target) in [
            ([0.0, 1.0, 3.0], [0.0, 1.0, 0.0]),
            ([2.0, 1.6, 1.0], [0.0, 1.0, 0.0]),
            ([-0.4, 1.6, 0.25], [0.3, 0.4, -4.0]),
            // Within the near plane, looking along the door.
            ([-0.4, 1.0, 0.05], [0.6, 0.7, 0.0]),
        ] {
            let (projection, view) = camera(eye, target);
            let (plain, clipped) = (
                projection * view,
                door.clipped(&projection, &view, eye.into()) * view,
            );
            for z in [0.2, 0.02, -0.02, -3.0, -400.0] {
                let at = p(0.2, 0.7, z).extend(1.0);
                let (a, b) = (plain * at, clipped * at);
                assert!((a.x - b.x).abs() + (a.y - b.y).abs() + (a.w - b.w).abs() < 1e-4);
                // Behind the opening it stays in the depth range; before it, not.
                assert_eq!(b.z >= -b.w, z < 0.0, "z {z} from {eye:?}");
                if z < 0.0 && a.x.abs() < a.w && a.y.abs() < a.w {
                    assert!(b.z <= b.w, "past the far plane: z {z} from {eye:?}");
                }
            }
        }
    }

    #[test]
    fn an_eye_at_the_opening_keeps_its_projection() {
        let eye = [0.0, 1.0, 0.005];
        let (projection, view) = camera(eye, [0.0, 1.0, -1.0]);
        assert_eq!(door().clipped(&projection, &view, eye.into()), projection);
    }

    /// The share of the screen the opening's triangles cover.
    fn covered(eye: [f32; 3], target: [f32; 3]) -> f32 {
        let (projection, view) = camera(eye, target);
        let triangles = door().triangles(&(projection * view), None);
        assert!(triangles
            .iter()
            .all(|c| c.w > 0.0 && c.z >= -c.w - 1e-4 * c.w));
        triangles
            .chunks(3)
            .map(|t| {
                let [a, b, c] = [t[0], t[1], t[2]].map(|c| (c.x / c.w, c.y / c.w));
                ((b.0 - a.0) * (c.1 - a.1) - (c.0 - a.0) * (b.1 - a.1)).abs() / 8.0
            })
            .sum()
    }

    #[test]
    fn it_fills_the_view_of_an_eye_right_at_it() {
        // 4 m off a 1 × 2 m door is 2/64 of a 90° view.
        assert!((covered([0.0, 1.0, 4.0], [0.0, 1.0, 0.0]) - 2.0 / 64.0).abs() < 1e-3);
        // Closer than the near plane, straight on and turned aside.
        for target in [[0.0, 1.0, -1.0], [0.3, 1.0, -1.0]] {
            assert!(covered([0.0, 1.0, 0.02], target) > 0.999);
        }
        // Behind the eye, or off to the side.
        assert_eq!(covered([0.0, 1.0, 4.0], [0.0, 1.0, 8.0]), 0.0);
        assert_eq!(covered([0.0, 1.0, 4.0], [40.0, 1.0, 3.0]), 0.0);
    }

    #[test]
    fn an_opening_seen_through_another_shows_only_beyond_it() {
        let (projection, view) = camera([0.0, 1.0, 4.0], [0.0, 1.0, 0.0]);
        let covers = |z: f32| {
            let mut inner = door();
            inner.corners.iter_mut().for_each(|c| c[2] = z);
            !inner.triangles(&(projection * view), Some(&door())).is_empty()
        };
        assert!(covers(-1.0) && !covers(1.0));
    }

    #[test]
    fn bounds_meet_only_where_they_overlap() {
        let at = |x: f32, y: f32| Vector4::new(x * 2.0, y * 2.0, 0.0, 2.0);
        let of = |x: f32| bounds(&[at(x, 0.0), at(x + 0.4, 0.0), at(x, 0.4)]).unwrap();
        let both = intersect(of(0.0), of(0.3)).unwrap();
        assert!((both[0] - 0.3).abs() < 1e-6 && (both[2] - 0.4).abs() < 1e-6);
        assert!(intersect(of(0.0), of(0.5)).is_none());
        assert!(bounds(&[]).is_none());
    }

    #[test]
    fn an_eye_leaning_through_is_in_the_other_frame() {
        let mut camera = Camera::default();
        camera.eye = [0.0, 1.0, 0.03];
        let inside = Frame::new(camera.clone(), Scene3D::sphere());
        let frame = Frame::with_portal(Frame::new(camera, Scene3D::cube()), door(), inside);
        let frame = Frame::with_close_up(frame, 0.01, Scene3D::cube());
        assert!(frame.close_up_at([-0.03, 1.0, 0.01]).is_some());
        assert!(frame.close_up_at([0.03, 1.0, -0.01]).is_none());
        let near = Views::of(&frame, [-0.03, 1.0, 0.01]);
        assert_eq!(near.inside.scene, Scene3D::cube());
        assert_eq!(near.through[0].frame.scene, Scene3D::sphere());
        let through = Views::of(&frame, [0.03, 1.0, -0.01]);
        assert_eq!(through.inside.scene, Scene3D::sphere());
        assert_eq!(through.through[0].frame.scene, Scene3D::cube());
        assert!(through.through[0].opening.distance(p(0.03, 1.0, -0.01)) > 0.0);
        // It sees what lies through the other frame's openings too.
        let mut far = frame.clone();
        let window = Opening::new(vec![[-0.5, 0.0, -9.0], [0.5, 0.0, -9.0], [0.5, 2.0, -9.0]]).unwrap();
        far.portals[0].frame = Frame::with_portal(far.portals[0].frame.clone(), window, frame.clone());
        assert_eq!(Views::of(&far, [0.03, 1.0, -0.01]).through.len(), 2);
        // From behind there is no opening.
        let mut behind = frame.clone();
        behind.camera.eye = [0.0, 1.0, -2.0];
        assert!(Views::of(&behind, [0.0, 1.0, -2.0]).through.is_empty());
    }

    #[test]
    fn eyes_switch_on_the_way_from_the_head_wherever_the_camera_is() {
        // The player has walked in; the camera, where the view was centred,
        // is still 1 m outside. Now they step back out, eyes ahead of the game.
        let mut camera = Camera::default();
        camera.eye = [0.0, 1.0, 1.0];
        let outside = Frame::new(camera.clone(), Scene3D::cube());
        let inside = Frame::new(camera, Scene3D::sphere());
        let frame = Frame::with_portal(inside, door().reversed(), outside);
        let out = [0.0, 1.0, 0.02];
        // Coming from the camera it never passes the opening.
        assert_eq!(Views::of(&frame, out).inside.scene, Scene3D::sphere());
        let frame = Frame::with_portals_from(frame, [0.0, 1.0, -0.01]);
        assert_eq!(Views::of(&frame, out).inside.scene, Scene3D::cube());
        let still_in = Views::of(&frame, [0.03, 1.0, -0.02]);
        assert_eq!(still_in.inside.scene, Scene3D::sphere());
        assert_eq!(still_in.through[0].frame.scene, Scene3D::cube());
    }

    /// The door 100 m off and 5 m up, a quarter turn round.
    fn far_door() -> Opening {
        let at = |x: f32, y: f32| [100.0, 5.0 + y, 40.0 - x];
        Opening::new(vec![at(-0.5, 0.0), at(0.5, 0.0), at(0.5, 2.0), at(-0.5, 2.0)]).unwrap()
    }

    #[test]
    fn an_opening_moves_onto_its_like_corner_for_corner() {
        let (here, there) = (door(), far_door());
        let moved = here.from_there(&there).unwrap();
        let onto = |x: f32, y: f32, z: f32| (moved * p(x, y, z).extend(1.0)).truncate();
        // Its right jamb's foot, and 3 m beyond it.
        assert!((onto(100.0, 5.0, 39.5) - p(0.5, 0.0, 0.0)).magnitude() < 1e-4);
        assert!((onto(97.0, 6.0, 40.0) - p(0.0, 1.0, -3.0)).magnitude() < 1e-4);
        // Not one starting from another corner, or cut short.
        let mut turned = there.corners.clone();
        turned.rotate_left(1);
        for other in [turned, there.corners[..3].to_vec()] {
            assert!(here.from_there(&Opening::new(other).unwrap()).is_err());
        }
    }

    #[test]
    fn a_rough_fit_leads_back_the_way_it_came() {
        // A corner a little off, where the fit is close to refused; and one twice.
        let mut rough = far_door().corners;
        rough[3][1] += 0.012;
        let mut twice = door().corners;
        twice.push(twice[3]);
        let mut twice_there = far_door().corners;
        twice_there.push(twice_there[3]);
        for (here, there) in [(door().corners, rough), (twice, twice_there)] {
            let (here, there) = (Opening::new(here).unwrap(), Opening::new(there).unwrap());
            let on = here.from_there(&there).unwrap();
            for back in [there.from_there(&here), there.reversed().from_there(&here.reversed())] {
                let round = on * back.unwrap() * p(0.3, 1.0, -5.0).extend(1.0);
                assert!((round.truncate() - p(0.3, 1.0, -5.0)).magnitude() < 1e-3, "{round:?}");
            }
        }
    }

    #[test]
    fn a_misfit_far_from_the_origin_is_refused_both_ways() {
        // The second pair's 1 cm and a bit rounds to under 1 cm out there.
        for (half, x, half_there) in [(0.52, 1_048_577.0, 0.5), (0.489_995, 4100.0, 0.5)] {
            let at = |x: f32, half: f32| Opening::new([[-half, 0.0], [half, 0.0], [half, 2.0], [-half, 2.0]].map(|[dx, y]| [x + dx, y, 0.0]).to_vec()).unwrap();
            let (here, there) = (at(0.0, half), at(x, half_there));
            assert!(here.from_there(&there).is_err() && there.from_there(&here).is_err());
        }
    }

    #[test]
    fn an_eye_leaning_through_to_elsewhere_is_there() {
        let mut camera = Camera::default();
        camera.eye = [0.0, 1.0, 0.03];
        let inside = Frame::new(camera.clone(), Scene3D::sphere());
        let frame = Frame::with_portal_to(Frame::new(camera.clone(), Scene3D::cube()), door(), far_door(), inside).unwrap();
        camera.eye = [0.03, 1.0, -0.01];
        let views = Views::of(&frame, camera.eye);
        assert_eq!(views.inside.scene, Scene3D::sphere());
        let there = Vector3::from(views.place.camera(&camera).eye);
        assert!((there - p(99.99, 6.0, 39.97)).magnitude() < 1e-4, "{there:?}");
        // And sees back through the door there.
        assert_eq!(views.through[0].frame.scene, Scene3D::cube());
        assert!(views.through[0].opening.distance(there) > 0.0);
    }

    #[test]
    fn the_headsets_room_draws_only_where_its_coordinates_hold() {
        let camera = Camera { eye: [0.0, 1.0, 0.03], ..Camera::default() };
        let frame = |scene| Frame::new(camera.clone(), scene);
        let place = |frame: &Frame, z: f32| {
            let views = Views::of(frame, [0.0, 1.0, z]);
            assert_eq!(views.inside.scene, if z > 0.0 { Scene3D::cube() } else { Scene3D::sphere() });
            views.place
        };
        let elsewhere = Frame::with_portal_to(frame(Scene3D::cube()), door(), far_door(), frame(Scene3D::sphere())).unwrap();
        let here = Frame::with_portal(frame(Scene3D::cube()), door(), frame(Scene3D::sphere()));
        assert_eq!(place(&elsewhere, 0.03).room(Some(())), Some(()));
        assert_eq!(place(&elsewhere, -0.01).room(Some(())), None);
        assert_eq!(place(&here, -0.01).room(Some(())), Some(()));
    }
}
