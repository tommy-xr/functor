//! `Frame.withCloseUp`: a scene drawn once more for only the slice between its
//! own near plane and the camera's. What is held up to the eye isn't cut open,
//! and the world keeps the depth precision of the camera's farther near plane.

use cgmath::Matrix4;
use serde::{Deserialize, Serialize};

use crate::Scene3D;

/// How much of the depth range the slice takes, in front of all that is there.
/// The world keeps the whole range, so what lies within this much of its near
/// plane (0.4 mm past 10 cm) shares it: a shell overlay there can cover what is
/// held, and hides its blended parts.
pub(crate) const DEPTH: f32 = 1.0 / 256.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CloseUp {
    pub near: f32,
    pub scene: Scene3D,
}

/// `projection` for only what lies from `near` to its own near plane, a hair
/// over so no seam shows (what blends is drawn twice in that 0.1%). `None` without such a slice: `near` isn't in front
/// of its near plane, or it is orthographic.
pub(crate) fn slice_projection(projection: &Matrix4<f32>, near: f32) -> Option<Matrix4<f32>> {
    let far = crate::depth_frame::near_far(projection).0 * 1.001;
    if projection.z.w != -1.0 || !(near > 0.0 && near * 1.001 < far) {
        return None;
    }
    let mut slice = *projection;
    slice.z.z = -(far + near) / (far - near);
    slice.w.z = -2.0 * far * near / (far - near);
    Some(slice)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Angle;
    use crate::Camera;
    use cgmath::vec4;

    fn camera() -> Camera {
        let mut camera = Camera::look_at([0.0; 3], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0], Angle::from_degrees(90.0));
        camera.near = 0.1;
        camera
    }

    #[test]
    fn the_slice_meets_the_near_plane_and_keeps_the_picture() {
        // An eye's lopsided projection.
        let whole = camera().projection_matrix_from_fov_angles(-0.9, 0.7, -0.9, 0.8);
        let slice = slice_projection(&whole, 0.01).unwrap();
        let depth = |m: &Matrix4<f32>, z: f32| {
            let clip = m * vec4(0.0, 0.0, -z, 1.0);
            clip.z / clip.w
        };
        assert!((depth(&slice, 0.01) + 1.0).abs() < 1e-4);
        assert!((depth(&slice, 0.1001) - 1.0).abs() < 1e-4);
        assert!((depth(&whole, 0.1) + 1.0).abs() < 1e-4);
        let at = vec4(0.02, -0.03, -0.05, 1.0);
        let (a, b) = (whole * at, slice * at);
        assert_eq!((a.x, a.y, a.w), (b.x, b.y, b.w));
    }

    #[test]
    fn no_slice_without_room_for_one() {
        let whole = camera().projection_matrix(1.0);
        for near in [0.1, 0.5, 0.0, -1.0, f32::NAN] {
            assert!(slice_projection(&whole, near).is_none(), "{near}");
        }
        let flat = cgmath::ortho(-1.0, 1.0, -1.0, 1.0, 0.1, 10.0);
        assert!(slice_projection(&flat, 0.01).is_none());
    }
}
