//! Trace a point on screen back to the `.fun` code that drew it.
//!
//! Nothing here runs on a normal frame. On a click, [`tagged_frame`] replays
//! `draw` (pure, so it rebuilds the same scene) under [`SourceHost`], which
//! remembers the call behind every scene node; [`pick`] then casts the click's
//! ray through that scene on the CPU, and [`pick_json`] names the source.
//!
//! A node's tag is the address of a [`SceneObject::Shared`] wrapped around it,
//! which every walker sees through. So the scene types carry no source field,
//! and the replayed frame still compares equal to the live one.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use cgmath::{InnerSpace, Matrix, Matrix3, Matrix4, Point3, SquareMatrix, Transform, Vector3};
use functor_lang::ir::Module;
use functor_lang::project::SourceMap;
use functor_lang::{EnteredCall, Host, HostReturn, RunError, Session, Span, Value};
use serde_json::json;

use crate::functor_lang_prelude::{
    frame_value, physics_scene_value, restore_ui_handlers, take_ui_handlers, without_memos,
    FunctorHost, FunctorLangFrame, FunctorLangScene, PrimingScope,
};
use crate::physics::{SteppedPhysics, DEFAULT_WORLD};
use crate::scene3d::{
    billboard_xform, facing_xform, text_layout, Aabb, ModelHandle, Scene3D, SceneObject, Shape,
    CUBE_BOUNDS, PLANE_BOUNDS, QUAD_BOUNDS,
};
use crate::texture::digesting;
use crate::timetravel::fnv1a;
use crate::{Camera, Frame};

/// One running function: where it was called, and from which call.
struct CallFrame {
    parent: Option<Rc<CallFrame>>,
    site: Span,
    element: Option<(&'static str, usize)>,
    /// As text: the values would keep every list a fold grew alive.
    args: Vec<String>,
}

/// The host call that built a scene node.
struct Tag {
    /// `Scene.cube`.
    path: String,
    span: Span,
    /// The function that made the call; `None` in a top-level value.
    frame: Option<Rc<CallFrame>>,
    /// Whether it was handed a scene, so did not make the object itself.
    wraps: bool,
    /// Keeps the node's address, this tag's key, from being reused.
    _node: Arc<SceneObject>,
}

type Tags = HashMap<*const SceneObject, Tag>;

/// [`FunctorHost`], tagging each scene it returns.
#[derive(Default)]
struct SourceHost {
    frames: Vec<Rc<CallFrame>>,
    tags: Tags,
}

impl SourceHost {
    fn tag(
        &mut self,
        scene: &mut Scene3D,
        path: &str,
        span: Span,
        frame: Option<Rc<CallFrame>>,
        wraps: bool,
    ) {
        let node = Arc::new(std::mem::replace(
            &mut scene.obj,
            SceneObject::Group(Vec::new()),
        ));
        scene.obj = SceneObject::Shared(node.clone());
        let tag = Tag {
            path: path.to_string(),
            span,
            frame,
            wraps,
            _node: node.clone(),
        };
        self.tags.insert(Arc::as_ptr(&node), tag);
    }

    /// Copy `old`'s tags onto `new`, the same tree rewritten without them:
    /// `Scene.animate` and its kin edit models in place, unsharing as they go.
    fn retag(&mut self, old: &Scene3D, new: &mut Scene3D) {
        // From here in, `new` was left as it was, tags and all.
        let kept = match &new.obj {
            SceneObject::Shared(inner) => Some(Arc::as_ptr(inner)),
            _ => None,
        };
        let mut chain = Vec::new();
        let mut obj = &old.obj;
        while let SceneObject::Shared(inner) = obj {
            if kept == Some(Arc::as_ptr(inner)) {
                break;
            }
            chain.push(Arc::as_ptr(inner));
            obj = inner;
        }
        if kept.is_none() {
            for (old, new) in children(obj).iter().zip(children_mut(&mut new.obj)) {
                self.retag(old, new);
            }
        }
        for key in chain.into_iter().rev() {
            let Some(tag) = self.tags.get(&key) else {
                continue;
            };
            let (path, span, frame) = (tag.path.clone(), tag.span, tag.frame.clone());
            let wraps = tag.wraps;
            self.tag(new, &path, span, frame, wraps);
        }
    }
}

impl Host for SourceHost {
    fn provides(&self, path: &str) -> bool {
        FunctorHost.provides(path)
    }

    fn traces_calls(&self) -> bool {
        true
    }

    fn enter_call(&mut self, call: EnteredCall<'_>) {
        self.frames.push(Rc::new(CallFrame {
            parent: self.frames.last().cloned(),
            site: call.site,
            element: call.element,
            args: call.args.iter().map(Value::preview).collect(),
        }));
    }

    fn exit_call(&mut self) {
        self.frames.pop();
    }

    fn call(
        &mut self,
        path: &str,
        mut args: Vec<Value>,
        span: Span,
    ) -> Result<HostReturn, RunError> {
        let rewrites = matches!(
            path,
            "Scene.animate" | "Scene.modelParts" | "Scene.withLightmap" | "Scene.facing"
        );
        let subject = args.last().and_then(scene_value);
        let wraps = subject.is_some();
        let before = subject.filter(|_| rewrites).cloned();
        let mut turned_in_place = false;
        if let ("Scene.facing", Some(scene)) = (path, &before) {
            // It looks at the node itself, so hand it one without tags. A
            // memo's own node has none and is there live too: it stays.
            let mut obj = &scene.obj;
            while let SceneObject::Shared(inner) = obj {
                if !self.tags.contains_key(&Arc::as_ptr(inner)) {
                    break;
                }
                obj = inner;
            }
            turned_in_place = matches!(obj, SceneObject::Group(_));
            let bare = Scene3D {
                obj: obj.clone(),
                xform: scene.xform,
            };
            *args.last_mut().expect("the scene") = Value::HostData(Rc::new(FunctorLangScene(bare)));
        }
        let returned = match path {
            // A repeated key would answer with its first caller's tags. (Its
            // builder may not capture draw values, so it builds the same scene.)
            "Scene.memo" => without_memos(|| FunctorHost.call(path, args, span)),
            _ => FunctorHost.call(path, args, span),
        };
        let value = match returned? {
            HostReturn::Value(value) => value,
            HostReturn::Apply(mut apply) => {
                // A memo shares what its builder returns. That is tagged, so
                // shared already: add the memo's own node, as live.
                let then = apply.then;
                apply.then = Box::new(move |built| {
                    let value = then(built)?;
                    let Some(scene) = scene_value(&value) else {
                        return Ok(value);
                    };
                    let obj = SceneObject::Shared(Arc::new(scene.obj.clone()));
                    let scene = Scene3D {
                        obj,
                        xform: scene.xform,
                    };
                    Ok(Value::HostData(Rc::new(FunctorLangScene(scene))))
                });
                return Ok(HostReturn::Apply(apply));
            }
        };
        let Some(mut scene) = scene_value(&value).cloned() else {
            return Ok(HostReturn::Value(value));
        };
        if let Some(before) = &before {
            // A facing group replaces the group; otherwise it wraps the node.
            match &mut scene.obj {
                SceneObject::Facing(items) if path == "Scene.facing" && !turned_in_place => {
                    self.retag(before, &mut items[0])
                }
                _ => self.retag(before, &mut scene),
            }
        }
        self.tag(&mut scene, path, span, self.frames.last().cloned(), wraps);
        Ok(HostReturn::Value(Value::HostData(Rc::new(
            FunctorLangScene(scene),
        ))))
    }
}

fn scene_value(value: &Value) -> Option<&Scene3D> {
    match value {
        Value::HostData(data) => data
            .as_any()
            .downcast_ref::<FunctorLangScene>()
            .map(|s| &s.0),
        _ => None,
    }
}

fn children(obj: &SceneObject) -> &[Scene3D] {
    match obj {
        SceneObject::Shared(inner) => children(inner),
        SceneObject::Group(items)
        | SceneObject::Material(_, items)
        | SceneObject::Opacity(_, items)
        | SceneObject::Cells(_, items)
        | SceneObject::CastShadows(_, items)
        | SceneObject::Resident(items)
        | SceneObject::Facing(items) => items,
        SceneObject::Instanced { template, .. } => std::slice::from_ref(template),
        SceneObject::Geometry(_) | SceneObject::Model(_) | SceneObject::Terrain(_) => &[],
    }
}

/// [`children`] of an object [`SourceHost::retag`] is about to wrap, so never
/// a `Shared`.
fn children_mut(obj: &mut SceneObject) -> &mut [Scene3D] {
    match obj {
        SceneObject::Group(items)
        | SceneObject::Material(_, items)
        | SceneObject::Opacity(_, items)
        | SceneObject::Cells(_, items)
        | SceneObject::CastShadows(_, items)
        | SceneObject::Resident(items)
        | SceneObject::Facing(items) => items,
        SceneObject::Instanced { template, .. } => std::slice::from_mut(template),
        _ => &mut [],
    }
}

/// Whether a top-level value must be built again to be tagged: it holds a
/// scene, or a function that may have captured one.
fn needs_tags(value: &Value) -> bool {
    // Each shared container once: a value can hold far more paths than nodes.
    let mut seen = HashSet::new();
    let mut work = vec![value];
    while let Some(value) = work.pop() {
        match value {
            Value::HostData(data) => {
                if data.as_any().is::<FunctorLangScene>() || data.as_any().is::<FunctorLangFrame>()
                {
                    return true;
                }
            }
            Value::Closure(_) | Value::Partial(_) => return true,
            Value::List(items) | Value::Tuple(items) | Value::Variant { args: items, .. } => {
                if seen.insert(Rc::as_ptr(items) as *const ()) {
                    work.extend(items.iter());
                }
            }
            Value::Record(fields) => {
                if seen.insert(Rc::as_ptr(fields) as *const ()) {
                    work.extend(fields.iter().map(|(_, value)| value));
                }
            }
            Value::Map(map) => map.for_each_unseen_leaf(&mut seen, |leaf| {
                work.extend(leaf.iter().map(|(_, value)| value))
            }),
            _ => {}
        }
    }
    false
}

/// A replayed frame whose scene nodes know the calls that built them.
pub struct TaggedFrame {
    pub frame: Frame,
    tags: Tags,
}

/// Replay `draw` with every scene node tagged. `live` is the running session
/// and `args` what the frame's own `draw` was called with; neither changes.
///
/// Top-level scenes were built at load, untagged, so those (and only those)
/// evaluate again in a throwaway session; decoded files, models and other
/// top-level data are the live values.
///
/// It reads what `draw` reads as it is now: call it before physics steps past
/// the frame shown. (A changed data file reloads the program anyway.)
pub fn tagged_frame(
    module: &Module,
    live: &Session,
    draw: &str,
    args: Vec<Value>,
) -> Result<TaggedFrame, RunError> {
    // Observation only: no repeated `Debug.log`s, no stray UI handlers.
    let _mute = functor_lang::suppress_trace();
    let handlers = take_ui_handlers();
    let mut host = SourceHost::default();
    let result = without_memos(|| {
        let keep = module
            .defs
            .iter()
            .filter_map(|def| Some((def.name.clone(), live.global(&def.name)?)))
            .filter(|(_, value)| !needs_tags(value))
            .collect();
        let session = Session::load_adopting(module, &mut host, keep, Default::default())
            .map_err(|failure| failure.error)?;
        session.call(draw, args, &mut host)
    });
    take_ui_handlers();
    restore_ui_handlers(handlers);
    let value = result?;
    let frame = frame_value(&value).cloned().ok_or_else(|| RunError {
        message: format!("`{draw}` returned {}, not a Frame", value.kind_name()),
        span: Span::new(0, 0),
    })?;
    Ok(TaggedFrame {
        frame,
        tags: host.tags,
    })
}

/// A drawn leaf under the click.
struct Hit<'a> {
    /// Along the ray.
    distance: f64,
    point: Point3<f64>,
    shape: &'static str,
    /// Which copy, under a `Scene.instanced`.
    instance: Option<usize>,
    /// The calls that built it, from the leaf outward.
    tags: Vec<&'a Tag>,
    /// Whether the call that made the leaf is known, not just one around it.
    exact: bool,
}

/// A leaf's triangles in its own space, kept for the walk: every copy under a
/// `Scene.instanced` tests the same ones.
struct Soup<'a> {
    positions: Cow<'a, [[f32; 3]]>,
    triangles: Cow<'a, [[u32; 3]]>,
    bounds: Aabb,
}

struct Walk<'a> {
    tags: &'a Tags,
    /// The same transform the renderer draws with.
    view: Matrix4<f32>,
    origin: Point3<f64>,
    direction: Vector3<f64>,
    near: f64,
    far: f64,
    tts: f32,
    path: Vec<&'a Tag>,
    facing: bool,
    instance: Option<usize>,
    hits: Vec<Hit<'a>>,
    skipped: Vec<String>,
    /// By the leaf's address in the frame.
    soups: HashMap<*const (), Rc<Soup<'a>>>,
}

impl<'a> Walk<'a> {
    fn node(&mut self, node: &'a Scene3D, world: &Matrix4<f32>) {
        let depth = self.path.len();
        let mut obj = &node.obj;
        let mut tagged = false;
        while let SceneObject::Shared(inner) = obj {
            if let Some(tag) = self.tags.get(&Arc::as_ptr(inner)) {
                self.path.push(tag);
                tagged = !tag.wraps;
            }
            obj = inner;
        }
        let local = world * node.xform;
        match obj {
            // Nothing under these draws.
            SceneObject::Resident(_) => {}
            SceneObject::Opacity(alpha, _) if *alpha == 0.0 => {}
            // The renderer ignores a material node's own transform.
            SceneObject::Material(_, items) => items.iter().for_each(|item| self.node(item, world)),
            SceneObject::Facing(items) => {
                let outer = std::mem::replace(&mut self.facing, true);
                items.iter().for_each(|item| self.node(item, &local));
                self.facing = outer;
            }
            SceneObject::Instanced {
                template,
                instances,
                ..
            } => {
                for (i, instance) in instances.iter().enumerate() {
                    let outer = self.instance.replace(i);
                    self.node(template, &(local * instance.matrix()));
                    self.instance = outer;
                }
            }
            SceneObject::Geometry(shape) => self.geometry(shape, &local, tagged),
            SceneObject::Model(model) => match &model.handle {
                ModelHandle::Data(data) if data.is_static() => {
                    self.triangles("model", model, &local, tagged, || {
                        let s = data.source();
                        ((&s.positions[..]).into(), (&s.triangles[..]).into())
                    })
                }
                ModelHandle::Data(data) if model.draws_part("") => {
                    let tts = self.tts;
                    self.triangles("model", model, &local, tagged, || {
                        let (rig, clips) = (data.skeleton(), data.animations());
                        let palette = match (&model.animation, clips.first()) {
                            (Some(pose), _) => {
                                crate::anim::rig_skinning_transforms(rig, clips, pose, &mut |_| {})
                            }
                            (None, Some(clip)) => rig.skinning_transforms_for(
                                &rig.sample_pose(clip, tts % clip.duration),
                            ),
                            (None, None) => {
                                vec![Matrix4::identity(); rig.get_joint_count() as usize]
                            }
                        };
                        (
                            data.skin_positions(&palette).into(),
                            (&data.source().triangles[..]).into(),
                        )
                    })
                }
                // `Scene.modelParts` left out its one, unnamed part.
                ModelHandle::Data(_) => {}
                ModelHandle::File(path) => self.skipped.push(format!("model {path}")),
            },
            SceneObject::Terrain(_) => self.skipped.push("terrain".to_string()),
            SceneObject::Group(_)
            | SceneObject::Opacity(..)
            | SceneObject::Cells(..)
            | SceneObject::CastShadows(..) => children(obj)
                .iter()
                .for_each(|item| self.node(item, &local)),
            SceneObject::Shared(_) => unreachable!("unwrapped above"),
        }
        self.path.truncate(depth);
    }

    fn geometry(&mut self, shape: &'a Shape, world: &Matrix4<f32>, tagged: bool) {
        match shape {
            Shape::Cube => self.solid("cube", world, tagged, |o, d| slab(o, d, &CUBE_BOUNDS)),
            Shape::Quad => self.solid("quad", world, tagged, |o, d| slab(o, d, &QUAD_BOUNDS)),
            Shape::Plane => self.solid("plane", world, tagged, |o, d| slab(o, d, &PLANE_BOUNDS)),
            Shape::Billboard => {
                let world = billboard_xform(world, &self.view);
                self.solid("billboard", &world, tagged, |o, d| slab(o, d, &QUAD_BOUNDS))
            }
            Shape::Sphere => self.solid("sphere", world, tagged, |o, d| round(o, d, 1.0)),
            // The unit cube's slab with a round wall: inside both at once.
            Shape::Cylinder => self.solid("cylinder", world, tagged, |o, d| {
                let caps = slab(o, d, &Aabb::new([-1e9, -0.5, -1e9], [1e9, 0.5, 1e9]))?;
                let across = |v: Vector3<f64>| Vector3::new(v.x, 0.0, v.z);
                let (o, d) = (across(o), across(d));
                let wall = if d.magnitude2() < 1e-18 {
                    (o.magnitude() <= 0.5).then_some((f64::NEG_INFINITY, f64::INFINITY))?
                } else {
                    round(o, d, 0.5)?
                };
                let (near, far) = (caps.0.max(wall.0), caps.1.min(wall.1));
                (near <= far).then_some((near, far))
            }),
            Shape::Text { text, layout } => {
                let bounds = text_layout::layout(text, *layout).bounds;
                let world = if self.facing {
                    facing_xform(world, &self.view)
                } else {
                    *world
                };
                self.solid("text", &world, tagged, |o, d| slab(o, d, &bounds))
            }
            Shape::Heightmap {
                rows,
                cols,
                heights,
            } => self.triangles("heightmap", shape, world, tagged, || {
                let (rows, cols) = (*rows as usize, *cols as usize);
                let mut positions = Vec::with_capacity(rows * cols);
                for r in 0..rows {
                    for c in 0..cols {
                        let x = c as f32 / (cols - 1) as f32 - 0.5;
                        let z = r as f32 / (rows - 1) as f32 - 0.5;
                        positions.push([x, heights.get(r * cols + c).copied().unwrap_or(0.0), z]);
                    }
                }
                let indices = crate::geometry::build_indices(rows, cols);
                let triangles: Vec<_> = indices
                    .chunks_exact(3)
                    .map(|t| [t[0], t[1], t[2]])
                    .collect();
                (positions.into(), triangles.into())
            }),
            Shape::ConvexPolygon { points } => {
                self.triangles("polygon", shape, world, tagged, || {
                    let positions: Vec<_> = points.iter().map(|[x, y]| [*x, *y, 0.0]).collect();
                    let fan: Vec<_> = (2..points.len() as u32).map(|i| [0, i - 1, i]).collect();
                    (positions.into(), fan.into())
                })
            }
            Shape::Mesh { mesh } => self.triangles("mesh", shape, world, tagged, || {
                ((&mesh.positions[..]).into(), (&mesh.triangles[..]).into())
            }),
        }
    }

    fn triangles<L>(
        &mut self,
        shape: &'static str,
        leaf: &'a L,
        world: &Matrix4<f32>,
        tagged: bool,
        build: impl FnOnce() -> (Cow<'a, [[f32; 3]]>, Cow<'a, [[u32; 3]]>),
    ) {
        let key = leaf as *const L as *const ();
        let soup = self.soups.entry(key).or_insert_with(|| {
            let (positions, triangles) = build();
            let mut bounds = Aabb::new([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
            for (p, axis) in positions
                .iter()
                .flat_map(|p| (0..3).map(move |axis| (p, axis)))
            {
                bounds.min[axis] = bounds.min[axis].min(p[axis]);
                bounds.max[axis] = bounds.max[axis].max(p[axis]);
            }
            Rc::new(Soup {
                positions,
                triangles,
                bounds,
            })
        });
        let Soup {
            positions,
            triangles,
            bounds,
        } = &*soup.clone();
        let near = self.near;
        self.solid(shape, world, tagged, |o, d| {
            slab(o, d, bounds)?;
            triangles
                .iter()
                .filter_map(|t| {
                    triangle(
                        o,
                        d,
                        t.map(|i| Vector3::from(positions[i as usize].map(f64::from))),
                    )
                })
                .filter(|t| *t >= near)
                .min_by(f64::total_cmp)
                .map(|t| (t, t))
        });
    }

    /// Test one leaf in its own space. `test` answers where the ray enters
    /// and leaves; an affine map keeps those distances, so they are world ones.
    fn solid(
        &mut self,
        shape: &'static str,
        world: &Matrix4<f32>,
        tagged: bool,
        test: impl Fn(Vector3<f64>, Vector3<f64>) -> Option<(f64, f64)>,
    ) {
        // Flattened to a line or a point: it draws no pixels.
        let Some(inverse) = world.cast::<f64>().and_then(|m| thickened(m).invert()) else {
            return;
        };
        let origin = inverse.transform_point(self.origin);
        let direction = inverse.transform_vector(self.direction);
        let Some((enter, exit)) = test(Vector3::new(origin.x, origin.y, origin.z), direction)
        else {
            return;
        };
        // Back faces draw, so from inside a solid its far wall shows.
        let distance = if enter >= self.near { enter } else { exit };
        if !(distance >= self.near && distance <= self.far) {
            return;
        }
        let point = self.origin + self.direction * distance;
        self.hits.push(Hit {
            distance,
            point,
            shape,
            instance: self.instance,
            tags: self.path.iter().rev().copied().collect(),
            exact: tagged,
        });
    }
}

/// `Scene.scaleXYZ(4.0, 3.0, 0.0)` still draws its flat side: give a collapsed
/// axis a sliver of depth, so the transform inverts.
fn thickened(mut m: Matrix4<f64>) -> Matrix4<f64> {
    let linear = Matrix3::from_cols(m.x.truncate(), m.y.truncate(), m.z.truncate());
    let sizes = [
        linear.x.magnitude(),
        linear.y.magnitude(),
        linear.z.magnitude(),
    ];
    if linear.determinant().abs() > 1e-12 * sizes.iter().product::<f64>() {
        return m;
    }
    // The direction the columns miss, and the local one they lose.
    let normal = |m: Matrix3<f64>| {
        let sides = [m.x.cross(m.y), m.y.cross(m.z), m.z.cross(m.x)];
        sides
            .into_iter()
            .max_by(|a, b| a.magnitude2().total_cmp(&b.magnitude2()))
            .expect("three")
    };
    let (out, lost) = (normal(linear), normal(linear.transpose()));
    if out.magnitude2() > 0.0 {
        let sliver = out.normalize() * 1e-6;
        let lost = lost.normalize();
        for axis in 0..3 {
            m[axis] += (sliver * lost[axis]).extend(0.0);
        }
    }
    m
}

/// Where a line meets a sphere at the origin. From its closest approach: the
/// textbook `b² - ac` runs out of digits far away.
fn round(o: Vector3<f64>, d: Vector3<f64>, radius: f64) -> Option<(f64, f64)> {
    let closest = -o.dot(d) / d.magnitude2();
    let half = ((radius * radius - (o + d * closest).magnitude2()) / d.magnitude2()).sqrt();
    half.is_finite().then_some((closest - half, closest + half))
}

fn slab(o: Vector3<f64>, d: Vector3<f64>, bounds: &Aabb) -> Option<(f64, f64)> {
    let (mut near, mut far) = (f64::NEG_INFINITY, f64::INFINITY);
    for axis in 0..3 {
        let (min, max) = (bounds.min[axis] as f64, bounds.max[axis] as f64);
        if d[axis] == 0.0 {
            if o[axis] < min || o[axis] > max {
                return None;
            }
            continue;
        }
        let (a, b) = ((min - o[axis]) / d[axis], (max - o[axis]) / d[axis]);
        near = near.max(a.min(b));
        far = far.min(a.max(b));
    }
    (near <= far && near.is_finite()).then_some((near, far))
}

/// Möller–Trumbore, both faces.
fn triangle(o: Vector3<f64>, d: Vector3<f64>, [a, b, c]: [Vector3<f64>; 3]) -> Option<f64> {
    let (e1, e2) = (b - a, c - a);
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det == 0.0 {
        return None;
    }
    let s = (o - a) / det;
    let u = s.dot(p);
    let q = s.cross(e1);
    let v = d.dot(q);
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0).then(|| e2.dot(q))
}

/// What a surface point (top-left origin, `size` in the same units) shows, as
/// JSON: `hit` (nearest, or null), `behind` (what it covers, nearest first)
/// and `skipped` (what this can't test, so might really be in front).
pub fn pick_json(
    tagged: &TaggedFrame,
    module: &Module,
    sources: &SourceMap,
    at: (f32, f32),
    size: (f32, f32),
    tts: f32,
) -> serde_json::Value {
    let camera: &Camera = &tagged.frame.camera;
    let Some(ray) = camera.to_world_ray(at.0, at.1, size.0, size.1) else {
        return json!({ "hit": null, "error": "the point is outside the surface, or the camera is degenerate" });
    };
    let direction = Vector3::from(ray.direction).cast::<f64>().expect("finite");
    // The clip planes are depths along the gaze, not along this ray.
    let gaze = (Vector3::from(camera.target) - Vector3::from(camera.eye)).normalize();
    let slant = gaze.cast::<f64>().expect("finite").dot(direction);
    let mut walk = Walk {
        tags: &tagged.tags,
        view: camera.view_matrix(),
        origin: Point3::from(ray.origin).cast::<f64>().expect("finite"),
        direction,
        near: camera.near as f64 / slant,
        far: camera.far as f64 / slant,
        tts,
        path: Vec::new(),
        facing: false,
        instance: None,
        hits: Vec::new(),
        skipped: Vec::new(),
        soups: HashMap::new(),
    };
    // The room first, as drawn: it keeps what it ties.
    if let Some(room) = tagged.frame.drawn_stand_in_room(false) {
        walk.node(room, &Matrix4::identity());
    }
    walk.node(&tagged.frame.scene, &Matrix4::identity());
    walk.hits.sort_by(|a, b| a.distance.total_cmp(&b.distance));
    walk.skipped.sort();
    walk.skipped.dedup();
    let eye = Point3::from(camera.eye).cast::<f64>().expect("finite");
    let names = Names {
        module,
        sources,
        eye,
    };
    let mut hits = walk.hits.iter().map(|hit| names.hit(hit));
    json!({
        "hit": hits.next(),
        "behind": hits.take(4).collect::<Vec<_>>(),
        "skipped": walk.skipped,
    })
}

/// Spans to file, line and text.
struct Names<'a> {
    module: &'a Module,
    sources: &'a SourceMap,
    eye: Point3<f64>,
}

impl Names<'_> {
    fn hit(&self, hit: &Hit) -> serde_json::Value {
        // The object's own expression: the leaf and what the same call wraps
        // around it, up to where it joins others in a group.
        // A piped call's span is its own step, so the whole pipe is their union.
        let source = hit.tags.first().map(|leaf| {
            let mut all = leaf.span;
            for tag in &hit.tags[1..] {
                let same_call = match (&tag.frame, &leaf.frame) {
                    (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                    (a, b) => a.is_none() && b.is_none(),
                };
                if !same_call || tag.path == "Scene.group" || !self.joined(all, tag.span) {
                    break;
                }
                all = Span::new(all.start.min(tag.span.start), all.end.max(tag.span.end));
            }
            all
        });
        // Who called the code that made it, innermost first; then, apart, the
        // calls that placed it later: `place(tree)`, where `tree` is top-level.
        let mut frames: Vec<&Rc<CallFrame>> = Vec::new();
        let mut made = 0;
        for (i, tag) in hit.tags.iter().enumerate() {
            let mut next = tag.frame.as_ref();
            while let Some(frame) = next.filter(|f| !frames.iter().any(|seen| Rc::ptr_eq(seen, f)))
            {
                frames.push(frame);
                next = frame.parent.as_ref();
            }
            // Around a scene from the model, even the first only placed it.
            if i == 0 && hit.exact {
                made = frames.len();
            }
        }
        let calls = |frames: &[&Rc<CallFrame>]| -> Vec<_> {
            // The host's own call of `draw` has no site.
            frames
                .iter()
                .filter(|frame| frame.site.end > 0)
                .map(|frame| {
                    let mut out = self.at(frame.site);
                    out["args"] = json!(frame.args);
                    if let Some((builtin, index)) = frame.element {
                        out["element"] = json!({ "of": builtin, "index": index });
                    }
                    out
                })
                .collect()
        };
        // What to edit to change its size, place or colour. Past a group, or on
        // one of many copies, an edit changes the others too.
        let mut shared = hit.instance.is_some();
        let mut modifiers = Vec::new();
        for tag in hit.tags.iter().skip(hit.exact as usize) {
            if tag.path == "Scene.group" {
                shared = true;
                continue;
            }
            let mut out = self.at(tag.span);
            out["call"] = json!(tag.path);
            out["shared"] = json!(shared);
            modifiers.push(out);
        }
        json!({
            "shape": hit.shape,
            "distance": (hit.point - self.eye).magnitude(),
            "position": [hit.point.x, hit.point.y, hit.point.z],
            "instance": hit.instance,
            "exact": hit.exact,
            "source": source.map(|span| self.at(span)),
            "stack": calls(&frames[..made]),
            "uses": calls(&frames[made..]),
            "modifiers": modifiers,
        })
    }

    /// Whether `outer` is written around `inner`, or is the next pipe step
    /// after it: not a later use of a `let`, or another definition's.
    fn joined(&self, inner: Span, outer: Span) -> bool {
        if outer.start <= inner.start && inner.end <= outer.end {
            return true;
        }
        let (file, ..) = self.sources.resolve(inner.start);
        let gap = outer.start.checked_sub(inner.end).and_then(|gap| {
            let from = inner.end - file.base;
            file.src.get(from..from + gap)
        });
        gap.is_some_and(|gap| {
            gap.lines().all(|line| {
                let code = line.split("//").next().unwrap_or_default();
                code.chars()
                    .all(|c| c.is_whitespace() || "|>()".contains(c))
            })
        })
    }

    fn at(&self, span: Span) -> serde_json::Value {
        let (file, line, col) = self.sources.resolve(span.start);
        let local = span.start - file.base..(span.end - file.base).min(file.src.len());
        let code = file.src.get(local).unwrap_or_default();
        let code = code.split_whitespace().collect::<Vec<_>>().join(" ");
        let code = match code.char_indices().nth(160) {
            Some((cut, _)) => format!("{}…", &code[..cut]),
            None => code,
        };
        let def = self
            .module
            .defs
            .iter()
            .find(|def| def.span.start <= span.start && span.start < def.span.end);
        json!({
            "file": file.path.file_name().map(|name| name.to_string_lossy()),
            "line": line,
            "col": col,
            "in": def.map(|def| &def.name),
            "code": code,
        })
    }
}

/// Pick in a loaded project's first frame (`draw(init, tts)`), headlessly: no
/// window, no GL, no `tick`. `replay_matches` is whether the tagged frame has
/// the content of the one an ordinary `draw` built. Declares the project's
/// bodies in this thread's physics world, so not for a thread running a game.
pub fn pick_project(
    project: &functor_lang::project::Project,
    at: (f32, f32),
    size: (f32, f32),
    tts: f32,
) -> Result<serde_json::Value, RunError> {
    let live = Session::load(&project.module, &mut FunctorHost).map_err(|failure| failure.error)?;
    let model = live.global("init").unwrap_or(Value::Bool(false));
    if live.global("physics").is_some() {
        // As the producer's `prime_physics`: twice, so a body placed from
        // another's pose lands, and a broken hook leaves the world as it was.
        let prime = || {
            let declared = live
                .call("physics", vec![model.clone()], &mut FunctorHost)
                .ok();
            if let Some(scene) = declared.as_ref().and_then(physics_scene_value) {
                SteppedPhysics::for_world(DEFAULT_WORLD).prime(scene);
            }
        };
        {
            let _priming = PrimingScope::enter();
            prime();
        }
        prime();
    }
    let args = crate::functor_lang_producer::draw_args(&live, "draw", model, tts as f64, 0.0);
    let drawn = live.call("draw", args.clone(), &mut FunctorHost)?;
    let tagged = tagged_frame(&project.module, &live, "draw", args)?;
    let mut out = pick_json(&tagged, &project.module, &project.sources, at, size, tts);
    // By content, not `==`: that compares models by id, and a top-level scene
    // that builds its own model builds a second one here.
    let content = |frame: &Frame| {
        fnv1a(&digesting(|| serde_json::to_vec(frame)).expect("a frame serializes"))
    };
    out["replay_matches"] = json!(frame_value(&drawn).map(content) == Some(content(&tagged.frame)));
    Ok(out)
}
