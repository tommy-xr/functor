//! Multiview (`GL_OVR_multiview2`): both eyes of a headset drawn by one set
//! of draw calls, into the two layers of one framebuffer.
//!
//! A frame is drawn as the left eye. Each vertex shader runs once per eye and,
//! for the right one, moves its clip position over with [`other_eye`]
//! ([`crate::shader`]'s wrapper), so geometry needs no change of its own.
//! Shading by the eye's position (highlights, fog) would still use the left's. Every program drawn into such a framebuffer
//! must be built for it, and only `Model.static`'s is: [`supports`] says
//! which frames hold nothing else. The rest draw once per eye.

use cgmath::{Matrix4, SquareMatrix};

use crate::{Frame, Light, ModelHandle, Scene3D, SceneObject};

/// The left eye's clip space to the right's, from each eye's projection and
/// view; `None` for a degenerate projection. Multiplied in `f64`: in `f32` it
/// drifts far from the origin.
pub fn other_eye(left: [Matrix4<f32>; 2], right: [Matrix4<f32>; 2]) -> Option<Matrix4<f32>> {
    let clip = |[projection, view]: [Matrix4<f32>; 2]| {
        Some(projection.cast::<f64>()? * view.cast::<f64>()?)
    };
    (clip(right)? * clip(left)?.invert()?).cast()
}

/// Whether everything `frame` draws can be drawn for both eyes at once.
pub fn supports(frame: &Frame) -> bool {
    let Frame {
        camera: _,
        clear_color: _,
        portals_from: _,
        scene,
        lights,
        render_targets,
        ui_targets,
        web_pages,
        portals,
        fog,
        skybox,
        sky_zenith,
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
        && fog.is_none()
        && skybox.is_none()
        && sky_zenith.is_none()
        && sprite_layers.is_empty()
        && !pure_2d
        && !passthrough
        && stand_in_room.is_none()
        && surface_grid.is_none()
        && fused_room.is_none()
        && !room_occlusion
        && close_up.is_none()
        && !lights.iter().any(Light::casts_shadows)
        && supports_scene(scene)
}

fn supports_scene(scene: &Scene3D) -> bool {
    match scene.obj.resolved() {
        SceneObject::Model(model) => {
            matches!(&model.handle, ModelHandle::Data(data) if data.is_static() && !data.has_layers())
        }
        SceneObject::Group(children) | SceneObject::CastShadows(_, children) => {
            children.iter().all(supports_scene)
        }
        // Draws nothing, whatever it holds.
        SceneObject::Resident(_) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Angle;
    use crate::Camera;
    use cgmath::Vector4;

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
        let other = other_eye(left, right).unwrap();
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
    fn a_flat_projection_has_no_other_eye() {
        let [left, _] = eyes();
        assert!(other_eye([Matrix4::from_scale(0.0), left[1]], left).is_none());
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
            context.set_other_eye(other_eye(left, right));
            assert!(!culled(angle), "one eye sees it at {angle}");
            context.set_other_eye(other_eye(left, left));
            assert_eq!(culled(angle), by_left);
        }
        context.set_other_eye(None);
        assert_ne!(culled(-0.8), culled(0.8), "only one side is outside the left eye");
        context.set_other_eye(other_eye(left, right));
        assert!(culled(-1.2) && culled(1.2) && culled(3.0));
    }

    fn frame(objects: Vec<SceneObject>) -> Frame {
        let node = |obj| Scene3D { obj, xform: Matrix4::from_scale(1.0) };
        Frame::new(Camera::default(), node(SceneObject::Group(objects.into_iter().map(node).collect())))
    }

    #[test]
    fn only_static_models_are_drawn_together() {
        let plain = || {
            let source = crate::model::ModelSource {
                positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                normals: vec![[0.0, 0.0, 1.0]; 3],
                triangles: vec![[0, 1, 2]],
                ..Default::default()
            };
            SceneObject::Model(crate::ModelDescription {
                handle: ModelHandle::Data(crate::model::ModelData::new(source).unwrap().into()),
                overrides: vec![],
                animation: None,
                while_pending: vec![],
                parts: vec![],
            })
        };
        assert!(supports(&frame(vec![plain()])));
        assert!(supports(&frame(vec![SceneObject::Resident(vec![Scene3D::cube()])])));
        assert!(!supports(&frame(vec![plain(), Scene3D::cube().obj])));
        // A file's model may be skinned: another program.
        let mut file = plain();
        if let SceneObject::Model(model) = &mut file {
            model.handle = ModelHandle::File("fox.glb".into());
        }
        assert!(!supports(&frame(vec![plain(), file])));

        let mut fogged = frame(vec![plain()]);
        fogged.fog = Some(crate::fog::Fog::linear(1.0, 2.0, 0.0, 0.0, 0.0));
        assert!(!supports(&fogged));
        let mut shadowed = frame(vec![plain()]);
        shadowed.lights = vec![Light::Directional {
            direction: [0.0, -1.0, 0.0],
            color: [1.0; 3],
            intensity: 1.0,
            casts_shadows: true,
            baked: false,
        }];
        assert!(!supports(&shadowed));
    }
}
