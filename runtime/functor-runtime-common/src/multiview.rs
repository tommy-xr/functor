//! Multiview (`GL_OVR_multiview2`): both eyes of a headset drawn by one set
//! of draw calls, into the two layers of one framebuffer.
//!
//! A frame is drawn as the left eye. Each vertex shader runs once per eye and,
//! for the right one, moves its clip position over with [`OtherEye::clip`]
//! ([`crate::shader`]'s wrapper), so geometry needs no change of its own.
//! Shading by the eye's position (highlights, fog, reflections) goes through
//! the shaders' `functorEye`. What is worked out per draw, not per vertex, is
//! the left eye's for both: the order translucent surfaces blend in, and which
//! way a billboard or label turns.
//!
//! Every program drawn into such a framebuffer must be built for it (with
//! [`SHADER_VERSION`]), and not all are: [`supports`] says which frames hold
//! only those. The rest draw once per eye.

use cgmath::{Matrix4, SquareMatrix, Vector3};

use crate::{Frame, Scene3D, SceneObject};

/// The GLSL version header of a program that draws both eyes at once.
pub const SHADER_VERSION: &str = "#version 300 es\n#extension GL_OVR_multiview2 : require";

/// The right eye, relative to the left.
#[derive(Clone, Copy, Debug)]
pub struct OtherEye {
    /// The left eye's clip space to the right's.
    pub clip: Matrix4<f32>,
    /// From the left eye's world position to the right's.
    pub offset: Vector3<f32>,
}

impl OtherEye {
    /// From each eye's projection and view; `None` for a degenerate one.
    /// Worked out in `f64`: in `f32` it drifts far from the origin.
    pub fn new(left: [Matrix4<f32>; 2], right: [Matrix4<f32>; 2]) -> Option<OtherEye> {
        let clip = |[projection, view]: [Matrix4<f32>; 2]| {
            Some(projection.cast::<f64>()? * view.cast::<f64>()?)
        };
        let eye = |[_, view]: [Matrix4<f32>; 2]| Some(view.cast::<f64>()?.invert()?.w.truncate());
        Some(OtherEye {
            clip: (clip(right)? * clip(left)?.invert()?).cast()?,
            offset: (eye(right)? - eye(left)?).cast()?,
        })
    }

    /// The shaders' `FunctorOtherEye` block (std140).
    pub(crate) fn block(&self) -> [[f32; 4]; 5] {
        let [x, y, z, w] = self.clip.into();
        [x, y, z, w, self.offset.extend(0.0).into()]
    }
}

/// The left eye's `projection` and `view`, and the right's (the left's again
/// without one), each as if that eye stood at the origin: for a sky, which is
/// as far from both.
pub(crate) fn about_each_eye(
    projection: &Matrix4<f32>,
    view: &Matrix4<f32>,
    other: Option<OtherEye>,
) -> [Matrix4<f32>; 2] {
    let mut view = *view;
    view.w = cgmath::vec4(0.0, 0.0, 0.0, 1.0);
    let left = projection * view;
    [left, other.map_or(left, |other| other.clip * left * Matrix4::from_translation(other.offset))]
}

/// Whether everything `frame` draws can be drawn for both eyes at once.
pub fn supports(frame: &Frame) -> bool {
    let Frame {
        camera: _,
        clear_color: _,
        portals_from: _,
        scene,
        lights: _,
        render_targets,
        ui_targets,
        web_pages,
        portals,
        fog: _,
        skybox: _,
        sky_zenith: _,
        sprite_layers,
        pure_2d,
        passthrough,
        stand_in_room,
        surface_grid,
        fused_room,
        room_occlusion,
        close_up,
    } = frame;
    render_targets.is_empty()
        && ui_targets.is_empty()
        && web_pages.is_empty()
        && portals.is_empty()
        && sprite_layers.is_empty()
        && !pure_2d
        && !passthrough
        && stand_in_room.is_none()
        && surface_grid.is_none()
        && fused_room.is_none()
        && !room_occlusion
        && close_up.is_none()
        && supports_scene(scene)
}

fn supports_scene(scene: &Scene3D) -> bool {
    match scene.obj.resolved() {
        SceneObject::Geometry(_) | SceneObject::Model(_) | SceneObject::Terrain(_) => true,
        SceneObject::Group(children)
        | SceneObject::Cells(_, children)
        | SceneObject::CastShadows(_, children)
        | SceneObject::Material(_, children)
        | SceneObject::Opacity(_, children)
        | SceneObject::Facing(children) => children.iter().all(supports_scene),
        SceneObject::Instanced { template, .. } => supports_scene(template),
        // Draws nothing, whatever it holds.
        SceneObject::Resident(_) => true,
        SceneObject::Shared(_) => unreachable!("resolved above"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Angle;
    use crate::scene3d::text_layout::TextLayout;
    use crate::scene3d::Shape;
    use crate::Camera;
    use cgmath::{InnerSpace, Vector4};

    /// Two canted eyes 64 mm apart, with a headset's lopsided fields of view.
    fn eyes() -> [[Matrix4<f32>; 2]; 2] {
        [(-0.032, 0.9, 0.7), (0.032, 0.7, 0.9)].map(|(x, left, right): (f32, f32, f32)| {
            let camera = Camera::look_at(
                [100.0 + x, 1.6, -50.0],
                [100.0 + 2.0 * x, 1.5, -49.0],
                [0.0, 1.0, 0.0],
                Angle::from_degrees(90.0),
            );
            [camera.projection_matrix_from_fov_angles(-left, right, -0.9, 0.8), camera.view_matrix()]
        })
    }

    #[test]
    fn other_eye_lands_on_the_right_eyes_pixels() {
        let [left, right] = eyes();
        let other = OtherEye::new(left, right).unwrap().clip;
        for (x, y, z) in [(0.0, 0.0, 0.5), (0.4, -0.3, 2.0), (-20.0, 5.0, 30.0), (60.0, 0.0, 90.0)] {
            let world = Vector4::new(100.0 + x, 1.6 + y, -50.0 + z, 1.0);
            let moved = other * (left[0] * left[1] * world);
            let exact = right[0] * right[1] * world;
            for (moved, exact) in [
                (moved.x / moved.w, exact.x / exact.w),
                (moved.y / moved.w, exact.y / exact.w),
            ] {
                // A twentieth of a pixel on a 1680-pixel eye.
                assert!((moved - exact).abs() < 6e-5, "{moved} vs {exact}");
            }
            assert!((moved.z / moved.w - exact.z / exact.w).abs() < 1e-5);
        }
    }

    #[test]
    fn its_offset_is_the_distance_between_the_eyes() {
        let [left, right] = eyes();
        let OtherEye { offset, .. } = OtherEye::new(left, right).unwrap();
        assert!((offset - cgmath::vec3(0.064, 0.0, 0.0)).magnitude() < 1e-4, "{offset:?}");
    }

    #[test]
    fn each_eye_sees_the_sky_from_its_own_middle() {
        let [left, right] = eyes();
        let seen = about_each_eye(&left[0], &left[1], OtherEye::new(left, right));
        for (seen, [projection, mut view]) in seen.into_iter().zip([left, right]) {
            view.w = cgmath::vec4(0.0, 0.0, 0.0, 1.0);
            for direction in [(0.0, 0.0, 1.0), (0.4, -0.3, 0.9), (-0.7, 0.2, 0.7)] {
                let ray = cgmath::Vector3::from(direction).extend(1.0);
                let (seen, exact) = (seen * ray, projection * view * ray);
                assert!((seen / seen.w - exact / exact.w).magnitude() < 1e-4, "{seen:?} vs {exact:?}");
            }
        }
        assert_eq!(about_each_eye(&left[0], &left[1], None)[1], about_each_eye(&left[0], &left[1], None)[0]);
    }

    #[test]
    fn a_flat_projection_has_no_other_eye() {
        let [left, _] = eyes();
        assert!(OtherEye::new([Matrix4::from_scale(0.0), left[1]], left).is_none());
    }

    #[test]
    fn a_model_is_culled_only_when_both_eyes_miss_it() {
        let [left, right] = eyes();
        let context = crate::SceneContext::new();
        let bounds = crate::scene3d::Aabb::new([-0.1; 3], [0.1; 3]);
        // Its angle to the side of straight ahead, 10 units away. The eyes see
        // 0.9 and 0.7 radians to one side, 0.7 and 0.9 to the other.
        let culled = |angle: f32| {
            let at = cgmath::vec3(100.0 + 10.0 * angle.sin(), 1.6, -50.0 + 10.0 * angle.cos());
            context.culled(&left[0], &left[1], &Matrix4::from_translation(at), &bounds)
        };
        for angle in [-0.8, 0.8] {
            context.set_other_eye(None);
            let by_left = culled(angle);
            context.set_other_eye(OtherEye::new(left, right));
            assert!(!culled(angle), "one eye sees it at {angle}");
            context.set_other_eye(OtherEye::new(left, left));
            assert_eq!(culled(angle), by_left);
        }
        context.set_other_eye(None);
        assert_ne!(culled(-0.8), culled(0.8), "only one side is outside the left eye");
        context.set_other_eye(OtherEye::new(left, right));
        assert!(culled(-1.2) && culled(1.2) && culled(3.0));
    }

    #[test]
    fn cells_draw_the_union_of_both_eyes() {
        use crate::cells::{tests::room, Cells, CellsData};
        let cells = Cells::new(CellsData {
            cells: vec![
                room([-1.0; 3], [0.0, 1.0, 1.0]),
                room([0.0, -1.0, -1.0], [1.0; 3]),
                room([2.0; 3], [3.0; 3]),
            ],
            ..Default::default()
        })
        .unwrap();
        let [left, right] = eyes();
        let context = crate::SceneContext::new();
        let visible = |x| {
            let world = Matrix4::from_translation(cgmath::vec3(x, 1.6, -50.0)) * Matrix4::from_scale(2.0);
            context.walk_cells(&cells, &left[0], &left[1], &world)
        };
        assert_eq!(visible(100.0), Some(vec![true, false, false]));
        context.set_other_eye(OtherEye::new(left, right));
        assert_eq!(visible(100.0), Some(vec![true, true, false]));
        assert_eq!(visible(99.95), Some(vec![false, true, false]));
        assert_eq!(visible(100.04), Some(vec![true, false, false]));
        assert_eq!(visible(98.0), None); // Right eye outside, no exterior portals.
    }

    #[test]
    fn a_doorway_only_in_the_right_frustum_stays_open() {
        let cells = crate::cells::tests::three_rooms();
        let context = crate::SceneContext::new();
        let camera = Camera::look_at([1.0, 1.0, 1.5], [2.0, 1.0, 1.5], [0.0, 1.0, 0.0], Angle::from_degrees(90.0));
        let view = camera.view_matrix();
        let left = camera.projection_matrix_from_fov_angles(-0.2, 0.2, -0.8, 0.8);
        let right = camera.projection_matrix_from_fov_angles(-0.8, 0.8, -0.8, 0.8);
        let visible = |projection| context.walk_cells(&cells, &projection, &view, &Matrix4::identity()).unwrap();
        assert!(!visible(left)[1]);
        let wide = visible(right);
        assert!(wide[1]);
        context.set_other_eye(OtherEye::new([left, view], [right, view]));
        assert_eq!(visible(left), wide);
    }

    fn frame(objects: Vec<SceneObject>) -> Frame {
        let node = |obj| Scene3D { obj, xform: Matrix4::from_scale(1.0) };
        Frame::new(Camera::default(), node(SceneObject::Group(objects.into_iter().map(node).collect())))
    }

    #[test]
    fn frames_with_a_shader_for_one_view_are_drawn_per_eye() {
        let cube = || Scene3D::cube();
        let drawn = |obj| supports(&frame(vec![cube().obj, obj]));
        assert!(drawn(SceneObject::Opacity(0.5, vec![cube()])));
        assert!(drawn(SceneObject::Geometry(Shape::Billboard)));

        assert!(drawn(Scene3D::text("exit", TextLayout::LABEL).obj));

        let terrain = crate::terrain::TerrainDescription::heightmap(
            "ground".into(), vec![], 10.0, 10.0, 0.0, 1.0,
        );
        assert!(drawn(Scene3D::terrain(terrain).obj));

        let cells = || SceneObject::Cells(crate::CellsNode::In(vec![0]), vec![cube()]);
        let node = |obj| Scene3D { obj, xform: Matrix4::from_scale(1.0) };
        assert!(drawn(cells()));
        assert!(drawn(SceneObject::Shared(SceneObject::Group(vec![cube(), node(cells())]).into())));
        assert!(drawn(SceneObject::Resident(vec![node(cells())])));

        let mut other = frame(vec![cube().obj]);
        other.fog = Some(crate::fog::Fog::linear(1.0, 2.0, 0.0, 0.0, 0.0));
        other.sky_zenith = Some([0.0; 3]);
        assert!(supports(&other));
        other.passthrough = true;
        assert!(!supports(&other));
    }
}
