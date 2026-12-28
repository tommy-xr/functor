//! `Model.fromScene`: a scene of primitives as one static model, so an asset
//! built from many boxes costs a draw per texture instead of one per node.
//! `Model.rig`: the same with joints that move.

use cgmath::{InnerSpace, Matrix3, Matrix4, SquareMatrix, Vector3, Zero};

use super::{instancing::expand_instanced, MaterialDescription, ModelHandle, Scene3D, SceneObject, Shape, TextureDescription};
use crate::color_space::srgb_to_linear3;
use crate::geometry::{cube_mesh_data, cylinder_mesh_data, plane_mesh_data, quad_mesh_data, sphere_mesh_data};
use crate::math::normal_matrix;
use crate::model::{GroupSource, JointSource, GroupLayer, ModelSource, MAX_JOINTS};
use crate::render::VertexPositionTexture;

/// What the triangles of one group share.
#[derive(Clone, PartialEq)]
struct Surface {
    texture: Option<TextureDescription>,
    unlit: bool,
    emissive: f32,
    layer: Option<GroupLayer>,
}

/// The enclosing material, as a merged model can draw it.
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

    /// One model of every group that has triangles.
    fn into_source(self) -> Result<ModelSource, String> {
        let mut source = ModelSource::default();
        for (surface, vertices, triangles) in self.0.into_iter().filter(|(_, _, t)| !t.is_empty()) {
            let base = source.positions.len() as u32;
            source.groups.push(GroupSource {
                first: source.triangles.len() as u32,
                count: triangles.len() as u32,
                texture: surface.texture,
                unlit: surface.unlit,
                emissive: surface.emissive,
                layer: surface.layer,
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
}

/// `scene` as one static model in the scene's own space. What a static model
/// can't draw is an error naming it.
pub fn merge(scene: &Scene3D) -> Result<ModelSource, String> {
    let mut merged = Merged::default();
    walk(scene, &Matrix4::identity(), None, &mut merged)?;
    if merged.0.iter().any(|(surface, ..)| surface.layer.is_some()) {
        return Err("Scene.additive, Scene.additiveTexture and Scene.reflection can't be merged: they blend (Model.rig takes them)".to_string());
    }
    merged.into_source()
}

/// One joint of [`rig`]: `scene` is in the joint's own space, whose origin
/// rests at `at` in its parent's.
pub struct RigJoint {
    pub name: String,
    pub parent: Option<String>,
    pub at: [f32; 3],
    pub scene: Scene3D,
}

/// `joints`' scenes as one skinned model, each following its joint rigidly.
pub fn rig(joints: &[RigJoint]) -> Result<ModelSource, String> {
    // Vertices name their joint in a byte.
    if joints.len() > MAX_JOINTS {
        return Err(format!("{} joints, but a model has at most {MAX_JOINTS}", joints.len()));
    }
    let mut merged = Merged::default();
    let mut skeleton: Vec<JointSource> = Vec::with_capacity(joints.len());
    // Where each joint rests in the model, and each group's vertices' joints.
    let mut rests: Vec<Vector3<f32>> = Vec::with_capacity(joints.len());
    let mut owners: Vec<Vec<u8>> = Vec::new();
    for (i, joint) in joints.iter().enumerate() {
        let of = |e: String| format!("joint {:?}: {e}", joint.name);
        let parent = match &joint.parent {
            None => None,
            Some(name) => Some(
                skeleton
                    .iter()
                    .position(|j| j.name == *name)
                    .ok_or_else(|| of(format!("no joint named {name:?} comes before it")))?,
            ),
        };
        let rest = Vector3::from(joint.at) + parent.map_or(Vector3::zero(), |p| rests[p]);
        walk(&joint.scene, &Matrix4::from_translation(rest), None, &mut merged).map_err(of)?;
        if merged.0.iter().any(|(surface, ..)| surface.emissive > 0.0) {
            return Err(of("a Model.static group with emissive can't go in a rig".to_string()));
        }
        owners.resize(merged.0.len(), Vec::new());
        for (owners, (_, vertices, _)) in owners.iter_mut().zip(&merged.0) {
            owners.resize(vertices.len(), i as u8);
        }
        rests.push(rest);
        skeleton.push(JointSource {
            name: joint.name.clone(),
            parent: parent.map(|p| p as u32),
            translation: joint.at,
            rotation: [0.0, 0.0, 0.0, 1.0],
        });
    }
    let drawn = owners.into_iter().zip(&merged.0).filter(|(_, (_, _, t))| !t.is_empty());
    let joints: Vec<[u8; 4]> = drawn.flat_map(|(owners, _)| owners).map(|j| [j, 0, 0, 0]).collect();
    let weights = vec![[1.0, 0.0, 0.0, 0.0]; joints.len()];
    Ok(ModelSource { joints, weights, skeleton, ..merged.into_source()? })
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
            if paint.is_some_and(|paint| paint.surface.layer.is_some()) {
                return Err("a material inside Scene.additive or Scene.reflection can't be merged".to_string());
            }
            let paint = paint_of(material)?;
            items.iter().try_for_each(|item| walk(item, outer, Some(&paint), out))
        }
        SceneObject::Group(items) => items.iter().try_for_each(|item| walk(item, &world, paint, out)),
        SceneObject::Instanced { template, instances, paints } => {
            walk(&expand_instanced(template, instances, paints.as_ref()), &world, paint, out)
        }
        SceneObject::Model(_) if paint.is_some_and(|paint| paint.surface.layer.is_some()) => {
            Err("a model inside Scene.additive or Scene.reflection can't be merged".to_string())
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
            surface: Surface { texture: texture.clone(), unlit, emissive: 0.0, layer: None },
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
        MaterialDescription::Additive { color, fresnel, texture } => {
            let mut paint = paint((*color).into(), texture, true, None)?;
            paint.surface.layer = Some(fresnel.map_or(GroupLayer::Additive, GroupLayer::Reflection));
            Ok(paint)
        }
        MaterialDescription::Multiply { .. } => Err("Scene.multiply can't be merged: it blends".to_string()),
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
    let whole = [GroupSource { first: 0, count: source.triangles.len() as u32, texture: None, unlit: false, emissive: 0.0, layer: None }];
    let groups = if source.groups.is_empty() { &whole[..] } else { &source.groups };
    for group in groups {
        let surface = Surface { texture: group.texture.clone(), unlit: group.unlit, emissive: group.emissive, layer: group.layer };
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

    fn model(source: ModelSource) -> Scene3D {
        Scene3D::model(crate::scene3d::ModelDescription {
            handle: ModelHandle::Data(std::sync::Arc::new(crate::model::ModelData::new(source).unwrap())),
            overrides: Vec::new(),
            animation: None,
            while_pending: Vec::new(),
            parts: Vec::new(),
        })
    }

    fn additive(child: Scene3D) -> Scene3D {
        let additive = MaterialDescription::Additive { color: cgmath::vec4(1.0, 1.0, 1.0, 1.0), fresnel: None, texture: None };
        node(SceneObject::Material(additive, vec![child]))
    }

    fn joint(name: &str, parent: Option<&str>, at: [f32; 3], scene: Scene3D) -> RigJoint {
        RigJoint { name: name.to_string(), parent: parent.map(str::to_string), at, scene }
    }

    #[test]
    fn a_rigs_shapes_follow_their_joints() {
        let glow = |child| node(SceneObject::Material(MaterialDescription::emissive(0.0, 1.0, 1.0, 1.0), vec![child]));
        // The hand's lit shape comes after the forearm's unlit one, so each
        // group holds vertices of several joints.
        let s = rig(&[
            joint("arm", None, [0.0, 1.0, 0.0], lit([1.0, 0.0, 0.0], cube())),
            joint("forearm", Some("arm"), [2.0, 0.0, 0.0], glow(cube())),
            joint("pivot", Some("forearm"), [0.0; 3], group(vec![])),
            joint("hand", Some("pivot"), [2.0, 0.0, 0.0], group(vec![lit([0.0, 1.0, 0.0], cube()), glow(cube())])),
        ])
        .unwrap();
        assert_eq!(s.groups.iter().map(|g| (g.count, g.unlit)).collect::<Vec<_>>(), [(24, false), (24, true)]);
        let centre = |positions: &[[f32; 3]], joint: u8| {
            let mine: Vec<_> = positions.iter().zip(&s.joints).filter(|(_, j)| j[0] == joint).map(|(p, _)| Vector3::from(*p)).collect();
            mine.iter().sum::<Vector3<f32>>() / mine.len() as f32
        };
        let near = |a: Vector3<f32>, b: [f32; 3]| assert!((a - Vector3::from(b)).magnitude() < 1e-4, "{a:?} is not {b:?}");
        near(centre(&s.positions, 0), [0.0, 1.0, 0.0]);
        near(centre(&s.positions, 1), [2.0, 1.0, 0.0]);
        near(centre(&s.positions, 3), [4.0, 1.0, 0.0]);
        // A quarter turn of the forearm swings the hand up, about the forearm.
        let model = crate::model::ModelData::new(s.clone()).unwrap();
        let turned = crate::anim::AnimExpr::Rotate {
            joint: "forearm".to_string(),
            euler: [0.0, 0.0, std::f32::consts::FRAC_PI_2],
            expr: Box::new(crate::anim::AnimExpr::Rest),
        };
        let palette = crate::anim::rig_skinning_transforms(model.skeleton(), model.animations(), &turned, &mut |_| panic!("a warning"));
        let posed = model.skin_positions(&palette);
        near(centre(&posed, 0), [0.0, 1.0, 0.0]);
        near(centre(&posed, 1), [2.0, 1.0, 0.0]);
        near(centre(&posed, 3), [2.0, 3.0, 0.0]);
        // One mesh per group, of its own vertices.
        let drawn = model.to_model();
        assert_eq!(drawn.meshes.iter().map(|m| m.unlit).collect::<Vec<_>>(), [false, true]);
    }

    #[test]
    fn a_bad_rig_says_so() {
        let shape = || lit([1.0; 3], cube());
        let mut bright = merge(&shape()).unwrap();
        bright.groups[0].emissive = 1.0;
        let bright = model(bright);
        let built = |joints: &[RigJoint]| rig(joints).and_then(crate::model::ModelData::new).map(|_| ()).unwrap_err();
        for (joints, says) in [
            (vec![joint("a", Some("b"), [0.0; 3], shape()), joint("b", None, [0.0; 3], shape())], "joint \"a\": no joint named \"b\" comes before it"),
            (vec![joint("a", None, [0.0; 3], shape()), joint("a", None, [0.0; 3], shape())], "\"a\" repeats"),
            (vec![joint("a", None, [0.0; 3], node(SceneObject::Opacity(0.5, vec![shape()])))], "joint \"a\": Scene.opacity"),
            (vec![joint("a", None, [0.0; 3], shape()), joint("b", None, [0.0; 3], bright)], "joint \"b\": a Model.static group with emissive"),
            (vec![joint("a", None, [0.0; 3], additive(shape()))], "joint \"a\": a material inside Scene.additive"),
            (vec![joint("a", None, [0.0; 3], group(vec![]))], "nothing to draw"),
            (vec![], "nothing to draw"),
            ((0..=MAX_JOINTS).map(|i| joint(&i.to_string(), None, [0.0; 3], shape())).collect(), "at most 200"),
        ] {
            let error = built(&joints);
            assert!(error.contains(says), "{error}");
        }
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
            (node(SceneObject::Material(MaterialDescription::Multiply { color: cgmath::vec4(1.0, 1.0, 1.0, 1.0), texture: None }, vec![cube()])), "Scene.multiply"),
            (additive(cube()), "Model.rig takes them"),
            (additive(model(merge(&lit([1.0; 3], cube())).unwrap())), "a model inside Scene.additive"),
        ] {
            let error = merge(&scene).unwrap_err();
            assert!(error.contains(says), "{error}");
        }
    }
}
