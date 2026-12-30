//! What is drawn at a point of the picture (`POST /pick`): the world position
//! and surface direction, from the depth the frame just rendered.
//!
//! Depth rather than a physics ray, so it answers for everything visible,
//! with or without a body.

use cgmath::{InnerSpace, Matrix4, SquareMatrix, Vector3, Vector4};
use glow::HasContext;

use crate::debug_protocol::PickHit;
use crate::{Camera, Viewport};

/// Window depth at the picked pixel and its four neighbours. A neighbour
/// outside the picture, or with nothing drawn, is `None`.
struct Depths {
    center: f32,
    left: Option<f32>,
    right: Option<f32>,
    down: Option<f32>,
    up: Option<f32>,
}

/// The pixel at `at` (0..1 across and down the picture), from the top left.
pub fn pixel(viewport: Viewport, at: [f32; 2]) -> [i32; 2] {
    let last = |size: u32| (size as i32 - 1).max(0);
    let (right, bottom) = (last(viewport.width), last(viewport.height));
    [
        ((at[0] * viewport.width as f32) as i32).clamp(0, right),
        ((at[1] * viewport.height as f32) as i32).clamp(0, bottom),
    ]
}

/// The surface drawn at `at` (0..1 across and down the picture), or `None`
/// where nothing wrote depth. Call right after the 3D pass, before overlays.
pub fn read(
    gl: &glow::Context,
    camera: &Camera,
    viewport: Viewport,
    at: [f32; 2],
) -> Result<Option<PickHit>, String> {
    read_with_close_up(gl, camera, viewport, at, None)
}

pub fn read_with_close_up(
    gl: &glow::Context,
    camera: &Camera,
    viewport: Viewport,
    at: [f32; 2],
    close_up: Option<&crate::close_up::CloseUp>,
) -> Result<Option<PickHit>, String> {
    let (width, height) = (viewport.width as i32, viewport.height as i32);
    if width == 0 || height == 0 {
        return Err("the picture has no size (a minimized window?)".to_string());
    }
    let [x, down] = pixel(viewport, at);
    // GL rows run bottom to top.
    let y = height - 1 - down;
    let depth = |dx: i32, dy: i32| -> Option<f32> {
        let (px, py) = (x + dx, y + dy);
        if px < 0 || py < 0 || px >= width || py >= height {
            return None;
        }
        let mut bytes = [0u8; 4];
        unsafe {
            gl.read_pixels(
                viewport.x as i32 + px,
                viewport.y as i32 + py,
                1,
                1,
                glow::DEPTH_COMPONENT,
                glow::FLOAT,
                glow::PixelPackData::Slice(Some(&mut bytes)),
            );
        }
        let depth = f32::from_ne_bytes(bytes);
        (depth < 1.0).then_some(depth)
    };
    // Drop older errors, so the check below is about these reads.
    unsafe { while gl.get_error() != glow::NO_ERROR {} }
    let depths = depth(0, 0).map(|center| Depths {
        center,
        left: depth(-1, 0),
        right: depth(1, 0),
        down: depth(0, -1),
        up: depth(0, 1),
    });
    let error = unsafe { gl.get_error() };
    if error != glow::NO_ERROR {
        return Err(format!("depth readback failed (GL error 0x{error:04x})"));
    }
    let world = camera.projection_matrix(viewport.aspect());
    let slice = close_up.and_then(|close| crate::close_up::slice_projection(&world, close.near));
    Ok(depths.and_then(|depths| hit(camera, [x, y], [width, height], &depths, slice)))
}

/// The hit at pixel [x, y] from the bottom left.
fn hit(camera: &Camera, [x, y]: [i32; 2], [width, height]: [i32; 2], d: &Depths, slice: Option<Matrix4<f32>>) -> Option<PickHit> {
    let world_projection = camera.projection_matrix(width as f32 / height as f32);
    // Ignore neighbours across the slice boundary when estimating the normal.
    use crate::close_up::DEPTH;
    let (projection, start, end) = match slice {
        Some(p) if d.center < DEPTH => (p, 0.0, DEPTH),
        Some(_) => (world_projection, DEPTH, 1.0),
        None => (world_projection, 0.0, 1.0),
    };
    let local = |z: f32| (z - start) / (end - start);
    let neighbour = |z: Option<f32>| {
        z.filter(|v| slice.is_none() || (*v < DEPTH) == (d.center < DEPTH)).map(local)
    };
    let d = Depths {
        center: local(d.center),
        left: neighbour(d.left),
        right: neighbour(d.right),
        down: neighbour(d.down),
        up: neighbour(d.up),
    };
    // f64: far depths differ only in f32's last bits.
    let to_world = (projection.cast::<f64>()?
        * camera.view_matrix().cast::<f64>()?)
    .invert()?;
    let world = |dx: i32, dy: i32, depth: f32| unproject(&to_world, [x + dx, y + dy], [width, height], depth);

    let center = world(0, 0, d.center);
    // Along each axis, the neighbour nearer in depth is the one on the same
    // surface; the other may be past its edge.
    let tangent = |before: Option<f32>, after: Option<f32>, axis: [i32; 2]| {
        let step = |depth: f32| (depth - d.center).abs();
        match (before, after) {
            (Some(b), a) if a.is_none_or(|a| step(b) < step(a)) => {
                Some(center - world(-axis[0], -axis[1], b))
            }
            (_, Some(a)) => Some(world(axis[0], axis[1], a) - center),
            _ => None,
        }
    };
    let normal = tangent(d.left, d.right, [1, 0])
        .zip(tangent(d.down, d.up, [0, 1]))
        .map(|(across, up)| across.cross(up).normalize())
        .filter(|n| n.x.is_finite() && n.y.is_finite() && n.z.is_finite());
    let eye = Vector3::from(camera.eye).cast::<f64>()?;
    Some(PickHit {
        position: center.cast::<f32>()?.into(),
        normal: normal.and_then(|n| n.cast::<f32>()).map(Into::into),
        distance: (center - eye).magnitude() as f32,
    })
}

/// The world point at a pixel's centre and window depth.
fn unproject(
    to_world: &Matrix4<f64>,
    [x, y]: [i32; 2],
    [width, height]: [i32; 2],
    depth: f32,
) -> Vector3<f64> {
    let ndc = |pixel: i32, extent: i32| (pixel as f64 + 0.5) / extent as f64 * 2.0 - 1.0;
    let p = to_world * Vector4::new(ndc(x, width), ndc(y, height), depth as f64 * 2.0 - 1.0, 1.0);
    p.truncate() / p.w
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: [i32; 2] = [640, 360];

    /// Window depth where the pixel's ray meets the plane through `point`
    /// facing `normal`.
    fn plane_depth(camera: &Camera, pixel: [i32; 2], point: [f64; 3], normal: [f64; 3]) -> f32 {
        let to_clip = camera.projection_matrix(640.0 / 360.0).cast::<f64>().unwrap()
            * camera.view_matrix().cast::<f64>().unwrap();
        let to_world = to_clip.invert().unwrap();
        let near = unproject(&to_world, pixel, SIZE, 0.0);
        let far = unproject(&to_world, pixel, SIZE, 1.0);
        let normal = Vector3::from(normal);
        let along = (Vector3::from(point) - near).dot(normal) / (far - near).dot(normal);
        let clip = to_clip * (near + (far - near) * along).extend(1.0);
        ((clip.z / clip.w + 1.0) / 2.0) as f32
    }

    fn pick_plane(camera: &Camera, [x, y]: [i32; 2], point: [f64; 3], normal: [f64; 3]) -> PickHit {
        let at = |dx, dy| plane_depth(camera, [x + dx, y + dy], point, normal);
        let depths = Depths {
            center: at(0, 0),
            left: Some(at(-1, 0)),
            right: Some(at(1, 0)),
            down: Some(at(0, -1)),
            up: Some(at(0, 1)),
        };
        hit(camera, [x, y], SIZE, &depths, None).unwrap()
    }

    fn assert_near(actual: [f32; 3], expected: [f32; 3], tolerance: f32) {
        for (a, e) in actual.iter().zip(expected) {
            assert!((a - e).abs() < tolerance, "{actual:?} is not {expected:?}");
        }
    }

    fn camera() -> Camera {
        Camera::look_at([0.0, 2.0, -6.0], [0.0, 1.0, 0.0], [0.0, 1.0, 0.0], crate::math::Angle::from_degrees(60.0))
    }

    #[test]
    fn a_floor_a_wall_and_a_ceiling_face_the_viewer() {
        for (pixel, point, normal) in [
            ([320, 60], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ([400, 200], [0.0, 0.0, 5.0], [0.0, 0.0, -1.0]),
            ([200, 340], [0.0, 4.0, 0.0], [0.0, -1.0, 0.0]),
        ] {
            let hit = pick_plane(&camera(), pixel, point, normal);
            assert_near(hit.normal.unwrap(), normal.map(|n| n as f32), 0.02);
            let off_plane: f64 = (0..3)
                .map(|i| (hit.position[i] as f64 - point[i]) * normal[i])
                .sum();
            assert!(off_plane.abs() < 0.001, "{hit:?}");
        }
    }

    #[test]
    fn an_orthographic_view_picks_too() {
        let mut camera = camera();
        camera.ortho_half_height = Some(5.0);
        let hit = pick_plane(&camera, [100, 100], [0.0; 3], [0.0, 1.0, 0.0]);
        assert_near(hit.normal.unwrap(), [0.0, 1.0, 0.0], 0.02);
        assert!(hit.position[1].abs() < 0.001, "{hit:?}");
    }

    /// At a wall's right edge the pixel past it is far behind; the normal
    /// still comes from the wall.
    #[test]
    fn an_edge_uses_the_neighbour_on_its_own_surface() {
        let camera = camera();
        let wall = |x, y| Some(plane_depth(&camera, [x, y], [0.0; 3], [0.0, 0.0, -1.0]));
        let mut depths = Depths {
            center: wall(320, 180).unwrap(),
            left: wall(319, 180),
            right: Some(plane_depth(&camera, [321, 180], [0.0, 0.0, 9.0], [0.0, 0.0, -1.0])),
            down: wall(320, 179),
            up: None,
        };
        let normal = |depths: &Depths| hit(&camera, [320, 180], SIZE, depths, None).unwrap().normal;
        assert_near(normal(&depths).unwrap(), [0.0, 0.0, -1.0], 0.02);
        // With no neighbour on an axis there is a position but no facing.
        depths.down = None;
        assert_eq!(normal(&depths), None);
    }
}
