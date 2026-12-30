//! `GET /scene/summary`: what a frame draws, counted and listed without
//! serializing the scene.

use std::collections::BTreeMap;

use cgmath::{Matrix4, SquareMatrix};
use serde::Serialize;

use crate::bounded_read::{bounded_text, Page, PageBuilder, ReadQuery};
use crate::debug_protocol::MirrorSnapshot;
use crate::scene3d::{ModelHandle, Scene3D, SceneObject, Shape};
use crate::source_pick::children;

/// `GET /scene/summary`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SceneSummary {
    /// As `/state` numbers `rendered_frames`.
    pub rendered_frames: u64,
    pub tts: f32,
    /// Every node by kind, groups and other wrappers included. An `instanced`
    /// or `resident` node counts once, without what is inside it.
    pub counts: BTreeMap<&'static str, usize>,
    pub lights: usize,
    /// Their own frames are not counted or listed.
    pub render_targets: usize,
    pub sprite_layers: usize,
    /// Depth-first, the 3D scene before the sprite layers.
    pub nodes: Page<SceneNodeSummary>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SceneNodeSummary {
    /// Child indices from the root: `scene/0/2`, `sprite_layers/0/1`.
    pub path: String,
    pub kind: &'static str,
    /// A model's file or label, a text, or the first thing an `instanced` node
    /// copies: at most 200 characters, then `…`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub name: Option<String>,
    /// Where its origin is, in the space of its root.
    pub position: [f32; 3],
    /// Copies an `instanced` node draws.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub instances: Option<usize>,
}

/// The kinds that draw something themselves: those listed unless `kind=`
/// names others.
const DRAWN: [&str; 13] = [
    "cube", "sphere", "cylinder", "quad", "billboard", "plane", "heightmap", "polygon", "mesh", "text", "model",
    "terrain", "instanced",
];
const WRAPPERS: [&str; 8] = ["material", "group", "opacity", "cells", "cast_shadows", "daylight", "resident", "facing"];

/// Each name is in [`DRAWN`] or [`WRAPPERS`].
fn kind(obj: &SceneObject) -> &'static str {
    match obj {
        SceneObject::Geometry(shape) => shape.name(),
        SceneObject::Model(_) => "model",
        SceneObject::Terrain(_) => "terrain",
        SceneObject::Instanced { .. } => "instanced",
        SceneObject::Material(..) => "material",
        SceneObject::Group(_) => "group",
        SceneObject::Opacity(..) => "opacity",
        SceneObject::Cells(..) => "cells",
        SceneObject::CastShadows(..) => "cast_shadows",
        SceneObject::Daylight(..) => "daylight",
        SceneObject::Resident(_) => "resident",
        SceneObject::Facing(_) => "facing",
        SceneObject::Shared(inner) => kind(inner),
    }
}

fn name(obj: &SceneObject) -> Option<String> {
    let name = match obj {
        SceneObject::Model(model) => match &model.handle {
            ModelHandle::File(path) => path,
            ModelHandle::Data(data) => data.label(),
        },
        SceneObject::Geometry(Shape::Text { text, .. }) => text,
        SceneObject::Instanced { template, .. } => {
            let copied = first_drawn(&template.obj)?;
            return name(copied).or_else(|| Some(kind(copied).to_string()));
        }
        _ => return None,
    };
    Some(bounded_text(name))
}

/// The first thing `obj` draws, wrappers looked through.
fn first_drawn(obj: &SceneObject) -> Option<&SceneObject> {
    let obj = obj.resolved();
    if DRAWN.contains(&kind(obj)) {
        return Some(obj);
    }
    if matches!(obj, SceneObject::Resident(_)) {
        return None;
    }
    children(obj).iter().find_map(|child| first_drawn(&child.obj))
}

struct Walk {
    kinds: Vec<String>,
    counts: BTreeMap<&'static str, usize>,
    nodes: PageBuilder<SceneNodeSummary>,
    path: Vec<usize>,
}

impl Walk {
    fn node(&mut self, root: &str, node: &Scene3D, outer: &Matrix4<f32>) {
        let obj = node.obj.resolved();
        // A material's own transform is not drawn with (`Scene3D::render`).
        let world = if matches!(obj, SceneObject::Material(..)) { *outer } else { outer * node.xform };
        let kind = kind(obj);
        *self.counts.entry(kind).or_default() += 1;
        if self.kinds.iter().any(|wanted| wanted == kind) {
            let path = &self.path;
            self.nodes.push_with(|| SceneNodeSummary {
                path: path.iter().fold(root.to_string(), |at, child| format!("{at}/{child}")),
                kind,
                name: name(obj),
                position: [world.w.x, world.w.y, world.w.z],
                instances: match obj {
                    SceneObject::Instanced { instances, .. } => Some(instances.len()),
                    _ => None,
                },
            });
        }
        // One's child is a template, the other's are not drawn.
        if matches!(obj, SceneObject::Instanced { .. } | SceneObject::Resident(_)) {
            return;
        }
        for (index, child) in children(obj).iter().enumerate() {
            self.path.push(index);
            self.node(root, child, &world);
            self.path.pop();
        }
    }
}

/// `limit=`, `kind=cube,model`.
pub struct SceneQuery {
    kinds: Vec<String>,
    limit: usize,
}

impl SceneQuery {
    pub fn parse(query: &str) -> Result<Self, String> {
        let query = ReadQuery::parse(query, &["kind"])?;
        let kinds = query.names("kind", &[&DRAWN[..], &WRAPPERS[..]].concat())?;
        Ok(SceneQuery {
            kinds: kinds.unwrap_or_else(|| DRAWN.map(String::from).to_vec()),
            limit: query.limit()?,
        })
    }
}

/// Summarize `snapshot` as `query` asks: `limit=`, `kind=cube,model`.
pub fn summarize(snapshot: &MirrorSnapshot, query: SceneQuery) -> SceneSummary {
    let frame = &snapshot.scene;
    let mut walk = Walk {
        kinds: query.kinds,
        counts: BTreeMap::new(),
        nodes: PageBuilder::new(query.limit),
        path: Vec::new(),
    };
    walk.node("scene", &frame.scene, &Matrix4::identity());
    for (index, layer) in frame.sprite_layers.iter().enumerate() {
        walk.node(&format!("sprite_layers/{index}"), &layer.scene, &Matrix4::identity());
    }
    SceneSummary {
        rendered_frames: snapshot.rendered_frames,
        tts: snapshot.tts,
        counts: walk.counts,
        lights: frame.lights.len(),
        render_targets: frame.render_targets.len(),
        sprite_layers: frame.sprite_layers.len(),
        nodes: walk.nodes.finish(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{Camera, Frame};

    fn snapshot(scene: Scene3D) -> MirrorSnapshot {
        let scene = Arc::new(Frame::new(Camera::default(), scene));
        MirrorSnapshot { rendered_frames: 7, tts: 1.5, view: None, scene }
    }

    fn at(x: f32, obj: SceneObject) -> Scene3D {
        Scene3D { obj, xform: Matrix4::from_translation(cgmath::vec3(x, 0.0, 0.0)) }
    }

    fn cubes(n: usize) -> Vec<Scene3D> {
        (0..n).map(|i| at(i as f32, SceneObject::Geometry(Shape::Cube))).collect()
    }

    #[test]
    fn a_summary_lists_what_is_drawn_where_it_is() {
        let copies = SceneObject::Instanced {
            template: Box::new(at(
                0.0,
                SceneObject::Group(vec![
                    at(0.0, SceneObject::Resident(vec![at(0.0, SceneObject::Geometry(Shape::Sphere))])),
                    Scene3D::cube(),
                ]),
            )),
            instances: vec![crate::scene3d::InstanceData::default(); 3].into(),
            paints: None,
        };
        let scene = at(
            10.0,
            SceneObject::Group(vec![
                at(1.0, SceneObject::Shared(Arc::new(SceneObject::Group(cubes(2))))),
                at(0.0, copies),
                at(0.0, SceneObject::Resident(cubes(5))),
            ]),
        );
        let summary = summarize(&snapshot(scene), SceneQuery::parse("").unwrap());
        let listed: Vec<_> =
            summary.nodes.items.iter().map(|n| (n.path.as_str(), n.kind, n.position[0], n.instances)).collect();
        assert_eq!(
            listed,
            [
                ("scene/0/0", "cube", 11.0, None),
                ("scene/0/1", "cube", 12.0, None),
                ("scene/1", "instanced", 10.0, Some(3)),
            ]
        );
        assert_eq!(summary.nodes.items[2].name.as_deref(), Some("cube"));
        assert_eq!(
            summary.counts,
            BTreeMap::from([("cube", 2), ("group", 2), ("instanced", 1), ("resident", 1)])
        );
    }

    #[test]
    fn a_large_scene_is_cut_at_the_limit_and_says_so() {
        let frame = snapshot(at(0.0, SceneObject::Group(cubes(5000))));
        let summary = summarize(&frame, SceneQuery::parse("limit=10").unwrap());
        assert_eq!((summary.nodes.items.len(), summary.nodes.total, summary.nodes.truncated), (10, 5000, true));
        assert_eq!(summary.counts["cube"], 5000);
        let groups = summarize(&frame, SceneQuery::parse("kind=group").unwrap()).nodes;
        assert_eq!((groups.total, groups.truncated, groups.items[0].path.as_str()), (1, false, "scene"));
        assert!(SceneQuery::parse("kind=boxes").err().unwrap().contains("one of cube, sphere"));
    }
}
