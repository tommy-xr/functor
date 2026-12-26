//! `Model.fromScene`: a scene of primitives as one static model, so an asset
//! built from many boxes costs a draw per texture instead of one per node.

use cgmath::{InnerSpace, Matrix3, Matrix4, SquareMatrix, Vector3};

use super::{instancing::expand_instanced, MaterialDescription, ModelHandle, Scene3D, SceneObject, Shape, TextureDescription};
use crate::color_space::srgb_to_linear3;
use crate::geometry::{cube_mesh_data, cylinder_mesh_data, plane_mesh_data, quad_mesh_data, sphere_mesh_data};
use crate::math::normal_matrix;
use crate::model::{GroupSource, ModelSource};
use crate::render::VertexPositionTexture;

/// What the triangles of one group share.
#[derive(Clone, PartialEq)]
struct Surface {
    texture: Option<TextureDescription>,
    unlit: bool,
    emissive: f32,
}

/// The enclosing material, as a static model can draw it.
#[derive(Clone)]
struct Paint {
    surface: Surface,
    /// Linear, multiplied into the texture.
    color: [f32; 3],
    /// `Scene.litWorldTexture`'s metres per repeat, in the model's space.
    tile: Option<f32>,
}

#[derive(Clone, Copy)]
struct Vertex {
    position: [f32; 3],
    normal: [f32; 3],
    uv: [f32; 2],
    color: [f32; 3],
}

/// The merged groups, in the order their surfaces were first seen.
#[derive(Default)]
struct Merged(Vec<(Surface, Vec<Vertex>, Vec<[u32; 3]>)>);

impl Merged {
    fn group(&mut self, surface: &Surface) -> (&mut Vec<Vertex>, &mut Vec<[u32; 3]>) {
        let at = self.0.iter().position(|(s, ..)| s == surface).unwrap_or_else(|| {
            self.0.push((surface.clone(), Vec::new(), Vec::new()));
            self.0.len() - 1
        });
        let (_, vertices, triangles) = &mut self.0[at];
        (vertices, triangles)
    }
}

/// `scene` as one static model in the scene's own space. What a static model
/// can't draw is an error naming it.
pub fn merge(scene: &Scene3D) -> Result<ModelSource, String> {
    let mut merged = Merged::default();
    walk(scene, &Matrix4::identity(), None, &mut merged)?;
    let mut source = ModelSource::default();
    for (surface, vertices, triangles) in merged.0.into_iter().filter(|(_, _, t)| !t.is_empty()) {
        let base = source.positions.len() as u32;
        source.groups.push(GroupSource {
            first: source.triangles.len() as u32,
            count: triangles.len() as u32,
            texture: surface.texture,
            unlit: surface.unlit,
            emissive: surface.emissive,
        });
        source.triangles.extend(triangles.iter().map(|t| t.map(|i| i + base)));
        for v in vertices {
            source.positions.push(v.position);
            source.normals.push(v.normal);
            source.uvs.push(v.uv);
            source.colors.push(v.color);
        }
    }
    if source.triangles.is_empty() {
        return Err("the scene has nothing to draw".to_string());
    }
    Ok(source)
}

fn walk(node: &Scene3D, outer: &Matrix4<f32>, paint: Option<&Paint>, out: &mut Merged) -> Result<(), String> {
    let world = outer * node.xform;
    match node.obj.resolved() {
        SceneObject::Geometry(shape) => {
            let paint = paint.ok_or("a shape has no material: give it one, like Scene.lit")?;
            let (vertices, indices) = shape_mesh(shape)?;
            add(&vertices, &indices, &world, paint, out);
            Ok(())
        }
        // The renderer ignores a material node's own transform.
        SceneObject::Material(material, items) => {
            let paint = paint_of(material)?;
            items.iter().try_for_each(|item| walk(item, outer, Some(&paint), out))
        }
        SceneObject::Group(items) => items.iter().try_for_each(|item| walk(item, &world, paint, out)),
        SceneObject::Instanced { template, instances, paints } => {
            walk(&expand_instanced(template, instances, paints.as_ref()), &world, paint, out)
        }
        SceneObject::Model(description) => match &description.handle {
            ModelHandle::Data(data) if data.is_static() && data.source().lightmap.is_none() => {
                add_model(data.source(), &world, out);
                Ok(())
            }
            _ => Err("a model that isn't an unlightmapped Model.static can't be merged".to_string()),
        },
        SceneObject::Opacity(..) => Err("Scene.opacity can't be merged: it blends".to_string()),
        SceneObject::CastShadows(..) => Err("Scene.castShadows can't be merged: put it around the model".to_string()),
        SceneObject::Terrain(_) => Err("Scene.terrain can't be merged".to_string()),
        SceneObject::Cells(..) => Err("Scene.cells and Scene.inCells can't be merged: merge each cell".to_string()),
        SceneObject::Facing(_) => Err("Scene.facing can't be merged: it turns to the camera".to_string()),
        SceneObject::Resident(_) => Err("Scene.keepResident can't be merged: it never draws".to_string()),
        SceneObject::Shared(_) => unreachable!("resolved"),
    }
}

fn shape_mesh(shape: &Shape) -> Result<(Vec<VertexPositionTexture>, Vec<u32>), String> {
    let vertex = |p: Vector3<f32>, n| VertexPositionTexture::new(p, cgmath::vec2(0.0, 0.0), n);
    Ok(match shape {
        Shape::Cube => cube_mesh_data(),
        Shape::Sphere => sphere_mesh_data(),
        Shape::Cylinder => cylinder_mesh_data(),
        Shape::Quad => quad_mesh_data(),
        Shape::Plane => plane_mesh_data(),
        // Flat-shaded, as it draws.
        Shape::Mesh { mesh } => {
            let corners = mesh.triangles.iter().flat_map(|t| {
                let [a, b, c] = t.map(|i| Vector3::from(mesh.positions[i as usize]));
                let n = functor_solid::face_normal(a, b, c);
                [a, b, c].map(|p| vertex(p, n))
            });
            (corners.collect(), (0..mesh.triangles.len() as u32 * 3).collect())
        }
        Shape::Billboard => return Err("Scene.billboard can't be merged: it turns to the camera".to_string()),
        Shape::Heightmap { .. } => return Err("Scene.heightmap can't be merged".to_string()),
        Shape::ConvexPolygon { .. } => return Err("a sprite can't be merged".to_string()),
        Shape::Text { .. } => return Err("Scene.text can't be merged".to_string()),
    })
}

fn paint_of(material: &MaterialDescription) -> Result<Paint, String> {
    let paint = |color: [f32; 4], texture: &Option<TextureDescription>, unlit, tile| {
        if color[3] < 1.0 {
            return Err("a see-through colour can't be merged: it blends".to_string());
        }
        Ok(Paint {
            surface: Surface { texture: texture.clone(), unlit, emissive: 0.0 },
            color: srgb_to_linear3([color[0], color[1], color[2]]),
            tile,
        })
    };
    match material {
        MaterialDescription::Color(color) => paint((*color).into(), &None, true, None),
        MaterialDescription::Emissive { color, texture } => paint((*color).into(), texture, true, None),
        MaterialDescription::Texture(texture) => paint([1.0; 4], &Some(texture.clone()), true, None),
        MaterialDescription::Lit { color, texture, normal_map, world_tile, glow } => {
            if normal_map.is_some() {
                return Err("a normal-mapped material can't be merged".to_string());
            }
            if *glow > 0.0 {
                return Err("a glowing Scene.instancedPaint can't be merged".to_string());
            }
            paint((*color).into(), texture, false, *world_tile)
        }
        MaterialDescription::SpriteTexture { .. } => Err("a sprite can't be merged".to_string()),
        MaterialDescription::Multiply { .. } | MaterialDescription::Additive { .. } => {
            Err("Scene.multiply, Scene.additive, Scene.additiveTexture and Scene.reflection can't be merged: they blend".to_string())
        }
    }
}

/// `p` along the two axes a world-tiled texture lies in on a face with
/// normal `n`: lit_material.rs's `worldAxes`. A face within a hair of 45°
/// takes the later axis, so a quad's two triangles agree.
fn world_axes(p: Vector3<f32>, n: Vector3<f32>) -> [f32; 2] {
    let a = n.map(f32::abs);
    if a.y > a.x.max(a.z) * 1.001 {
        [if n.y > 0.0 { p.x } else { -p.x }, p.z]
    } else if a.x > a.z * 1.001 {
        [if n.x > 0.0 { -p.z } else { p.z }, -p.y]
    } else {
        [if n.z > 0.0 { p.x } else { -p.x }, -p.y]
    }
}

/// Mirroring transforms turn triangles inside out; keep them counter-clockwise.
fn winding(world: &Matrix4<f32>) -> impl Fn([u32; 3]) -> [u32; 3] {
    // Affine, so this is the linear part's determinant.
    let mirrored = world.determinant() < 0.0;
    move |[a, b, c]| if mirrored { [a, c, b] } else { [a, b, c] }
}

fn placed(world: &Matrix4<f32>, normals: &Matrix3<f32>, position: Vector3<f32>, normal: Vector3<f32>) -> (Vector3<f32>, Vector3<f32>) {
    let n = normals * normal;
    ((world * position.extend(1.0)).truncate(), if n.magnitude2() > 0.0 { n.normalize() } else { normal })
}

fn add(vertices: &[VertexPositionTexture], indices: &[u32], world: &Matrix4<f32>, paint: &Paint, out: &mut Merged) {
    let normals = normal_matrix(world);
    let placed: Vec<Vertex> = vertices
        .iter()
        .map(|v| {
            let (p, n) = placed(world, &normals, v.position, v.normal);
            Vertex { position: p.into(), normal: n.into(), uv: v.uv.into(), color: paint.color }
        })
        .collect();
    let (to, triangles) = out.group(&paint.surface);
    let base = to.len() as u32;
    let wound = winding(world);
    let corners = indices.chunks_exact(3).map(|t| wound([t[0], t[1], t[2]]));
    let Some(tile) = paint.tile else {
        to.extend(placed);
        triangles.extend(corners.map(|t| t.map(|i| i + base)));
        return;
    };
    // The texture's axes follow each triangle's face, on the side its shading
    // normals point (the live shader picks them per pixel), so corners aren't
    // shared. Edges are taken before the translation, whose rounding far from
    // the origin could split a flat face between two axes.
    for t in corners {
        let [a, b, c] = t.map(|i| (world * vertices[i as usize].position.extend(0.0)).truncate());
        let [na, nb, nc] = t.map(|i| Vector3::from(placed[i as usize].normal));
        let face = (b - a).cross(c - a);
        let facing = if face.dot(na + nb + nc) < 0.0 { -face } else { face };
        let first = to.len() as u32;
        to.extend(t.map(|i| {
            let v = placed[i as usize];
            let uv = world_axes(v.position.into(), facing).map(|x| x / tile);
            Vertex { uv, ..v }
        }));
        triangles.push([first, first + 1, first + 2]);
    }
}

/// A static model's groups, under their own textures: like its draw, it
/// ignores the enclosing material.
fn add_model(source: &ModelSource, world: &Matrix4<f32>, out: &mut Merged) {
    let normals = normal_matrix(world);
    let wound = winding(world);
    let whole = [GroupSource { first: 0, count: source.triangles.len() as u32, texture: None, unlit: false, emissive: 0.0 }];
    let groups = if source.groups.is_empty() { &whole[..] } else { &source.groups };
    for group in groups {
        let surface = Surface { texture: group.texture.clone(), unlit: group.unlit, emissive: group.emissive };
        let (to, triangles) = out.group(&surface);
        let mut moved = std::collections::HashMap::new();
        for t in &source.triangles[group.first as usize..][..group.count as usize] {
            triangles.push(wound(*t).map(|i| {
                *moved.entry(i).or_insert_with(|| {
                    let k = i as usize;
                    let (p, n) = placed(world, &normals, source.positions[k].into(), source.normals[k].into());
                    to.push(Vertex {
                        position: p.into(),
                        normal: n.into(),
                        uv: source.uvs.get(k).copied().unwrap_or_default(),
                        color: source.colors.get(k).copied().unwrap_or([1.0; 3]),
                    });
                    to.len() as u32 - 1
                })
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color_space::srgb_to_linear;
    use crate::scene3d::{InstanceData, MeshData};
    use cgmath::{vec4, SquareMatrix};

    fn node(obj: SceneObject) -> Scene3D {
        Scene3D { obj, xform: Matrix4::identity() }
    }
    fn at(xform: Matrix4<f32>, child: Scene3D) -> Scene3D {
        Scene3D { obj: SceneObject::Group(vec![child]), xform }
    }
    fn lit(color: [f32; 3], child: Scene3D) -> Scene3D {
        node(SceneObject::Material(MaterialDescription::lit(color[0], color[1], color[2], 1.0), vec![child]))
    }
    fn cube() -> Scene3D {
        node(SceneObject::Geometry(Shape::Cube))
    }
    fn group(items: Vec<Scene3D>) -> Scene3D {
        node(SceneObject::Group(items))
    }
    /// Every triangle's winding agrees with its normals.
    fn faces_out(s: &ModelSource) -> bool {
        s.triangles.iter().all(|t| {
            let [a, b, c] = t.map(|i| Vector3::from(s.positions[i as usize]));
            t.iter().all(|&i| (b - a).cross(c - a).dot(s.normals[i as usize].into()) > 0.0)
        })
    }

    #[test]
    fn plain_colours_share_a_group_and_keep_their_place() {
        let glow = MaterialDescription::emissive(1.0, 1.0, 1.0, 1.0);
        let scene = group(vec![
            lit([1.0, 0.0, 0.0], cube()),
            node(SceneObject::Material(glow, vec![cube()])),
            at(Matrix4::from_translation(cgmath::vec3(5.0, 0.0, 0.0)), lit([0.5, 1.0, 0.0], cube())),
        ]);
        let s = merge(&scene).unwrap();
        assert_eq!(s.groups.iter().map(|g| (g.first, g.count, g.unlit)).collect::<Vec<_>>(), [(0, 24, false), (24, 12, true)]);
        assert_eq!(s.colors[0], [1.0, 0.0, 0.0]);
        assert_eq!(s.colors[24], [srgb_to_linear(0.5), 1.0, 0.0]);
        assert!(s.positions[24..48].iter().all(|p| p[0] >= 4.5));
        assert!(faces_out(&s));
        crate::model::ModelData::new(s).unwrap();
    }

    #[test]
    fn copies_take_their_transforms_and_tints() {
        let copy = |x: f32| InstanceData { tint: [0.5; 3], ..InstanceData::at([x, 0.0, 0.0]).scaled(2.0) };
        let scene = node(SceneObject::Instanced {
            template: Box::new(lit([1.0; 3], cube())),
            instances: vec![copy(0.0), copy(10.0)].into(),
            paints: None,
        });
        let s = merge(&scene).unwrap();
        assert_eq!((s.groups.len(), s.triangles.len()), (1, 24));
        assert_eq!(s.colors[0], [srgb_to_linear(0.5); 3]);
        assert!(s.positions[24..].iter().all(|p| (p[0] - 10.0).abs() == 1.0));
    }

    #[test]
    fn mirrored_and_squashed_shapes_face_out() {
        for shape in [Shape::Cube, Shape::Cylinder, Shape::Quad, Shape::Plane] {
            let shape = || node(SceneObject::Geometry(shape.clone()));
            let xform = Matrix4::from_nonuniform_scale(-1.0, 3.0, 0.2);
            assert_eq!(
                faces_out(&merge(&lit([1.0; 3], shape())).unwrap()),
                faces_out(&merge(&at(xform, lit([1.0; 3], shape()))).unwrap()),
            );
        }
        let xform = Matrix4::from_nonuniform_scale(-1.0, 3.0, 0.2);
        assert!(faces_out(&merge(&at(xform, lit([1.0; 3], cube()))).unwrap()));
    }

    #[test]
    fn world_tiles_lie_along_each_face() {
        let texture = TextureDescription::File("wall.png".into());
        let material = || MaterialDescription::Lit {
            color: vec4(1.0, 1.0, 1.0, 1.0),
            texture: Some(texture.clone()),
            normal_map: None,
            world_tile: Some(2.0),
            glow: 0.0,
        };
        let s = merge(&at(Matrix4::from_scale(4.0), node(SceneObject::Material(material(), vec![cube()])))).unwrap();
        assert_eq!(s.groups[0].texture.as_ref(), Some(&texture));
        // 4 m faces at 2 m a repeat: two repeats each way, on every face.
        for (i, t) in s.triangles.iter().enumerate() {
            for axis in 0..2 {
                let at = t.map(|v| s.uvs[v as usize][axis]);
                assert_eq!(at.iter().cloned().fold(f32::MIN, f32::max) - at.iter().cloned().fold(f32::MAX, f32::min), 2.0, "triangle {i}");
            }
        }
        // A plane's normal is +Y whatever its winding: u runs along +x.
        let s = merge(&node(SceneObject::Material(material(), vec![node(SceneObject::Geometry(Shape::Plane))]))).unwrap();
        assert!(s.positions.iter().zip(&s.uvs).all(|(p, uv)| *uv == [p[0] / 2.0, p[2] / 2.0]));
    }

    #[test]
    fn a_curved_sides_quads_keep_one_axis() {
        let material = MaterialDescription::Lit {
            color: vec4(1.0, 1.0, 1.0, 1.0),
            texture: Some(TextureDescription::File("wall.png".into())),
            normal_map: None,
            world_tile: Some(1.0),
            glow: 0.0,
        };
        let s = merge(&at(Matrix4::from_scale(3.0), node(SceneObject::Material(material, vec![node(SceneObject::Geometry(Shape::Cylinder))])))).unwrap();
        // u follows ±z or ±x; by where a side triangle sits, never both.
        let mut axes = std::collections::HashMap::new();
        for t in &s.triangles {
            let p = t.map(|i| Vector3::from(s.positions[i as usize]));
            if (p[1] - p[0]).cross(p[2] - p[0]).normalize().y.abs() > 0.5 {
                continue;
            }
            let by_x = t.iter().zip(&p).all(|(&i, p)| (s.uvs[i as usize][0].abs() - p.x.abs()).abs() < 1e-4);
            let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize();
            let side = ((n.x * 100.0).round() as i32, (n.z * 100.0).round() as i32);
            assert_eq!(*axes.entry(side).or_insert(by_x), by_x, "side {side:?}");
        }
        assert!(axes.values().any(|&x| x) && axes.values().any(|&x| !x));
    }

    #[test]
    fn models_merge_under_their_own_colours() {
        let mesh = MeshData { positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], triangles: vec![[0, 1, 2]] };
        let inner = merge(&lit([0.0, 1.0, 0.0], node(SceneObject::Geometry(Shape::Mesh { mesh: std::sync::Arc::new(mesh) })))).unwrap();
        let model = Scene3D::model(crate::scene3d::ModelDescription {
            handle: ModelHandle::Data(std::sync::Arc::new(crate::model::ModelData::new(inner.clone()).unwrap())),
            overrides: Vec::new(),
            animation: None,
            while_pending: Vec::new(),
            parts: Vec::new(),
        });
        assert_eq!(merge(&model).unwrap(), inner);
    }

    #[test]
    fn an_empty_mesh_adds_no_group() {
        let mesh = std::sync::Arc::new(MeshData { positions: vec![], triangles: vec![] });
        let empty = MaterialDescription::emissive(1.0, 1.0, 1.0, 1.0);
        let empty = node(SceneObject::Material(empty, vec![node(SceneObject::Geometry(Shape::Mesh { mesh }))]));
        let s = merge(&group(vec![empty, lit([1.0; 3], cube())])).unwrap();
        assert_eq!(s.groups.len(), 1);
        crate::model::ModelData::new(s).unwrap();
    }

    #[test]
    fn what_cannot_merge_says_so() {
        let billboard = lit([1.0; 3], node(SceneObject::Geometry(Shape::Billboard)));
        for (scene, says) in [
            (cube(), "no material"),
            (group(vec![]), "nothing to draw"),
            (billboard, "Scene.billboard"),
            (node(SceneObject::CastShadows(false, vec![lit([1.0; 3], cube())])), "Scene.castShadows"),
            (node(SceneObject::Opacity(0.5, vec![cube()])), "Scene.opacity"),
        ] {
            let error = merge(&scene).unwrap_err();
            assert!(error.contains(says), "{error}");
        }
    }
}
