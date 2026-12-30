//! Trace a point on screen back to the `.fun` code that drew it.
//!
//! Nothing here runs on a normal frame. On a click, [`tagged_frame`] replays
//! `draw` (pure, so it rebuilds the same scene) under [`SourceHost`], which
//! remembers the call behind every scene node; [`pick_json`] then casts the
//! click's or the controller's ray through that scene on the CPU, and names
//! the source.
//!
//! A node's tag is the address of a [`SceneObject::Shared`] wrapped around it,
//! which every walker sees through. So the scene types carry no source field,
//! and the replayed frame still compares equal to the live one.

use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use cgmath::{
    InnerSpace, Matrix, Matrix3, Matrix4, Point3, SquareMatrix, Transform, Vector3, Zero,
};
use functor_lang::ir::Module;
use functor_lang::project::SourceMap;
use functor_lang::{EnteredCall, Host, HostReturn, RunError, Session, Span, Value};
use serde::Deserialize;
use serde_json::json;

use crate::anim::{default_skinning_transforms, rig_skinning_transforms, AnimExpr};
use crate::animation::Animation;
use crate::asset::gltf_externals;
use crate::asset::pipelines::{HeightmapData, ModelPipeline};
use crate::debug_protocol::{Pick, PickHit};
use crate::functor_lang_prelude::{
    frame_value, lower_sprite, physics_scene_value, restore_ui_handlers, sprite_parts,
    take_ui_handlers, without_memos, FunctorHost, FunctorLangFrame, FunctorLangScene, PrimingScope,
};
use crate::functor_lang_producer::draw_args;
use crate::haptics::Hand;
use crate::model::{Model, Skeleton};
use crate::physics::{SteppedPhysics, DEFAULT_WORLD};
use crate::render::VertexPositionTextureSkinned;
use crate::scene3d::{
    billboard_xform, facing_xform, text_layout, Aabb, MaterialDescription, ModelDescription,
    ModelHandle, Scene3D, SceneObject, Shape, CUBE_BOUNDS, PLANE_BOUNDS, QUAD_BOUNDS,
};
use crate::terrain::{hydrated_heightmap, TerrainDescription};
use crate::viewer::DebugCamera;
use crate::texture::digesting;
use crate::timetravel::fnv1a;
use crate::{Camera, Frame, TrackingPose, WorldRay, XrInputSnapshot};

/// One running function: where it was called, and from which call.
struct CallFrame {
    parent: Option<Rc<CallFrame>>,
    site: Span,
    element: Option<(&'static str, usize)>,
    /// As text: the values would keep every list a fold grew alive.
    args: Vec<String>,
}

/// A host call that built a scene node or a sprite.
#[derive(Clone)]
struct Call {
    /// `Scene.cube`.
    path: String,
    span: Span,
    /// The function that made the call; `None` in a top-level value.
    frame: Option<Rc<CallFrame>>,
    /// Whether it was handed a scene or sprite, so did not make the object itself.
    wraps: bool,
}

impl Call {
    /// Whether it drew all that is below: one sprite is several nodes.
    fn whole(&self) -> bool {
        !self.wraps && self.path.starts_with("Sprite.") && !self.groups()
    }

    /// Whether it only joins objects: an edit to it changes them all.
    fn groups(&self) -> bool {
        matches!(self.path.as_str(), "Scene.group" | "Sprite.group")
    }
}

/// The call that built a scene node, and the node: kept so that its address,
/// this tag's key, isn't reused.
struct Tag {
    call: Call,
    _node: Arc<SceneObject>,
}

type Tags = HashMap<*const SceneObject, Tag>;

/// [`FunctorHost`], tagging each scene it returns.
#[derive(Default)]
struct SourceHost {
    frames: Vec<Rc<CallFrame>>,
    tags: Tags,
    /// The call that built each sprite, by the address of its fields, kept
    /// likewise. Plain data: it has nodes to tag only once a frame draws it.
    sprites: HashMap<*const Vec<Value>, (Call, Rc<Vec<Value>>)>,
}

impl SourceHost {
    fn tag(&mut self, scene: &mut Scene3D, call: Call) {
        let node = Arc::new(std::mem::replace(
            &mut scene.obj,
            SceneObject::Group(Vec::new()),
        ));
        scene.obj = SceneObject::Shared(node.clone());
        let tag = Tag {
            call,
            _node: node.clone(),
        };
        self.tags.insert(Arc::as_ptr(&node), tag);
    }

    /// `sprite` lowered again for the layer a frame draws it in, its nodes
    /// tagged with the calls that built each part.
    fn layer(&mut self, sprite: &Value) -> Result<Scene3D, String> {
        let sprites = std::mem::take(&mut self.sprites);
        let scene = lower_sprite(sprite, &mut |sprite, mut scene| {
            let built = sprite_parts(sprite).and_then(|parts| sprites.get(&Rc::as_ptr(parts)));
            if let Some((call, _)) = built {
                self.tag(&mut scene, call.clone());
            }
            scene
        });
        self.sprites = sprites;
        scene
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
            let call = tag.call.clone();
            self.tag(new, call);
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
        let wraps = subject.is_some() || args.last().is_some_and(|arg| sprite_parts(arg).is_some());
        let drawn = match path {
            "Frame.create2D" | "Frame.with2D" => args.get(1).cloned(),
            _ => None,
        };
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
        let call = Call {
            path: path.to_string(),
            span,
            frame: self.frames.last().cloned(),
            wraps,
        };
        // Others only pass one on: `Binary.require`.
        if let (true, Some(parts)) = (path.starts_with("Sprite."), sprite_parts(&value)) {
            let key = Rc::as_ptr(parts);
            self.sprites.insert(key, (call, parts.clone()));
            return Ok(HostReturn::Value(value));
        }
        if let (Some(sprite), Some(frame)) = (drawn, frame_value(&value)) {
            let mut frame = frame.clone();
            let layer = frame.sprite_layers.last_mut().expect("the layer it added");
            layer.scene = self
                .layer(&sprite)
                .map_err(|message| RunError { message, span })?;
            let frame = Value::HostData(Rc::new(FunctorLangFrame(frame)));
            return Ok(HostReturn::Value(frame));
        }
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
        self.tag(&mut scene, call);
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

pub(crate) fn children(obj: &SceneObject) -> &[Scene3D] {
    match obj {
        SceneObject::Shared(inner) => children(inner),
        SceneObject::Group(items)
        | SceneObject::Material(_, items)
        | SceneObject::Opacity(_, items)
        | SceneObject::Cells(_, items)
        | SceneObject::CastShadows(_, items)
        | SceneObject::Daylight(_, items)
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
        | SceneObject::Daylight(_, items)
        | SceneObject::Resident(items)
        | SceneObject::Facing(items) => items,
        SceneObject::Instanced { template, .. } => std::slice::from_mut(template),
        _ => &mut [],
    }
}

/// Whether a top-level value must be built again to be tagged: it holds a
/// scene or a sprite, or a function that may have captured one.
fn needs_tags(value: &Value) -> bool {
    // Each shared container once: a value can hold far more paths than nodes.
    let mut seen = HashSet::new();
    let mut work = vec![value];
    while let Some(value) = work.pop() {
        if sprite_parts(value).is_some() {
            return true;
        }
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
        let session = Session::load_adopting(module, &mut host, keep, live.records().cloned().unwrap_or_default())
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
    /// Which of the frame's 2D layers it is on; `None` in the 3D scene.
    layer: Option<usize>,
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
    layer: Option<usize>,
    hits: Vec<Hit<'a>>,
    skipped: Vec<String>,
    /// By the leaf's address in the frame, and for a model file its mesh's.
    soups: HashMap<(*const (), *const ()), Rc<Soup<'a>>>,
    /// Model files read again for this click; `None` for one that can't be.
    models: HashMap<&'a str, Option<Rc<Model>>>,
    /// Likewise heightmaps not drawn yet.
    heightmaps: HashMap<&'a str, Option<Arc<HeightmapData>>>,
}

impl<'a> Walk<'a> {
    fn node(&mut self, node: &'a Scene3D, world: &Matrix4<f32>) {
        let depth = self.path.len();
        let mut obj = &node.obj;
        let mut tagged = false;
        while let SceneObject::Shared(inner) = obj {
            if let Some(tag) = self.tags.get(&Arc::as_ptr(inner)) {
                self.path.push(tag);
                tagged = !tag.call.wraps;
            }
            obj = inner;
        }
        let local = world * node.xform;
        match obj {
            // Nothing under these draws.
            SceneObject::Resident(_) => {}
            SceneObject::Opacity(alpha, _) if *alpha == 0.0 => {}
            // `Sprite.opacity(0.0)`: sprites carry it in their colour.
            SceneObject::Material(
                MaterialDescription::Emissive { color, .. }
                | MaterialDescription::SpriteTexture { color, .. },
                _,
            ) if self.layer.is_some() && color.w == 0.0 => {}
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
                    self.triangles("model", address(model), &local, tagged, || {
                        let s = data.source();
                        ((&s.positions[..]).into(), (&s.triangles[..]).into())
                    })
                }
                ModelHandle::Data(data) if model.draws_part("") => {
                    let tts = self.tts;
                    self.triangles("model", address(model), &local, tagged, || {
                        let palette =
                            palette(data.skeleton(), data.animations(), &model.animation, tts);
                        (
                            data.skin_positions(&palette).into(),
                            (&data.source().triangles[..]).into(),
                        )
                    })
                }
                // `Scene.modelParts` left out its one, unnamed part.
                ModelHandle::Data(_) => {}
                ModelHandle::File(path) => self.model_file(path, model, &local, tagged),
            },
            SceneObject::Terrain(terrain) => self.terrain(terrain, &local, tagged),
            SceneObject::Group(_)
            | SceneObject::Opacity(..)
            | SceneObject::Cells(..)
            | SceneObject::CastShadows(..)
            | SceneObject::Daylight(..) => children(obj)
                .iter()
                .for_each(|item| self.node(item, &local)),
            SceneObject::Shared(_) => unreachable!("unwrapped above"),
        }
        self.path.truncate(depth);
    }

    fn model_file(
        &mut self,
        path: &'a str,
        node: &'a ModelDescription,
        world: &Matrix4<f32>,
        tagged: bool,
    ) {
        let read = || read_model(path);
        let Some(model) = self.models.entry(path).or_insert_with(read).clone() else {
            self.skipped.push(format!("model {path}"));
            return;
        };
        let skinned = model.skeleton.get_joint_count() > 0;
        let tts = self.tts;
        let joints = OnceCell::new();
        let pose = || palette(&model.skeleton, &model.animations, &node.animation, tts);
        let first = self.hits.len();
        for mesh in model
            .meshes
            .iter()
            .filter(|mesh| node.draws_part(&mesh.part))
        {
            // As drawn: joints alone place a skinned mesh. Its pose is this
            // node's; a static one's triangles serve every node.
            let (key, world) = match skinned {
                true => (address(node).0, *world),
                false => (std::ptr::null(), world * mesh.transform),
            };
            self.triangles("model", (key, address(mesh).0), &world, tagged, || {
                mesh.mesh
                    .with_source(|vertices, indices| {
                        let positions: Vec<[f32; 3]> = vertices
                            .iter()
                            .map(|v| match skinned {
                                true => posed(v, joints.get_or_init(pose)),
                                false => v.position.into(),
                            })
                            .collect();
                        let triangles: Vec<_> = indices
                            .chunks_exact(3)
                            .map(|t| [t[0], t[1], t[2]])
                            // A file can hold any index.
                            .filter(|t| t.iter().all(|i| (*i as usize) < positions.len()))
                            .collect();
                        (positions.into(), triangles.into())
                    })
                    .expect("decoded for this click, never drawn")
            });
        }
        // One object, however many meshes the ray goes through.
        let nearest = self
            .hits
            .drain(first..)
            .min_by(|a, b| a.distance.total_cmp(&b.distance));
        self.hits.extend(nearest);
    }

    /// Its surface at full detail; the one drawn is within its
    /// `maxPixelError`. Its grass is not tested.
    fn terrain(&mut self, terrain: &'a TerrainDescription, world: &Matrix4<f32>, tagged: bool) {
        // Drawn already, its samples (or its stand-in's) are here; headless,
        // decode the file.
        let decode = || {
            let read = read_now(&terrain.heightmap)?;
            let bytes: &[u8] = &read;
            // As for a model: a bad file must not take the game down.
            let heights = std::panic::catch_unwind(|| HeightmapData::decode(bytes));
            Some(Arc::new(heights.ok()?))
        };
        let Some(heights) = hydrated_heightmap(&terrain.source()).or_else(|| {
            let heightmaps = &mut self.heightmaps;
            heightmaps
                .entry(&terrain.heightmap)
                .or_insert_with(decode)
                .clone()
        }) else {
            self.skipped.push(format!("terrain {}", terrain.heightmap));
            return;
        };
        let near = self.near;
        self.solid("terrain", world, tagged, |o, d| {
            relief(o, d, terrain, &heights, near).map(|t| (t, t))
        });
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
            } => self.triangles("heightmap", address(shape), world, tagged, || {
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
                self.triangles("polygon", address(shape), world, tagged, || {
                    let positions: Vec<_> = points.iter().map(|[x, y]| [*x, *y, 0.0]).collect();
                    let fan: Vec<_> = (2..points.len() as u32).map(|i| [0, i - 1, i]).collect();
                    (positions.into(), fan.into())
                })
            }
            Shape::Mesh { mesh } => self.triangles("mesh", address(shape), world, tagged, || {
                ((&mesh.positions[..]).into(), (&mesh.triangles[..]).into())
            }),
        }
    }

    fn triangles(
        &mut self,
        shape: &'static str,
        key: (*const (), *const ()),
        world: &Matrix4<f32>,
        tagged: bool,
        build: impl FnOnce() -> (Cow<'a, [[f32; 3]]>, Cow<'a, [[u32; 3]]>),
    ) {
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
        // A sprite has no depth to lose, so losing any axis leaves it no pixels.
        let world = world.cast::<f64>().map(|m| match self.layer {
            Some(_) => m,
            None => thickened(m),
        });
        let Some(inverse) = world.and_then(|m| m.invert()) else {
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
            layer: self.layer,
            tags: self.path.iter().rev().copied().collect(),
            exact: tagged || self.path.last().is_some_and(|tag| tag.call.whole()),
        });
    }
}

/// A leaf's key in [`Walk::soups`].
fn address<L>(leaf: &L) -> (*const (), *const ()) {
    (leaf as *const L as *const (), std::ptr::null())
}

/// A file's bytes, shared with the project's reader where it holds them: a
/// model can be tens of megabytes.
type Bytes = Box<dyn std::ops::Deref<Target = [u8]>>;

/// An asset's bytes if they are at hand: a project file, or a URL's cached
/// download. A click neither waits for a transfer nor starts one.
#[cfg(not(target_arch = "wasm32"))]
fn read_now(path: &str) -> Option<Bytes> {
    if crate::io::is_remote_path(path) {
        return Some(Box::new(crate::io::remote_cached(path)?));
    }
    if let Ok(bytes) = std::fs::read(path) {
        return Some(Box::new(bytes));
    }
    crate::debug_protocol::validate_project_asset_path(path).ok()?;
    Some(Box::new(crate::storage::project_reader()?.peek(path)?))
}

/// A browser has none at hand.
#[cfg(target_arch = "wasm32")]
fn read_now(_path: &str) -> Option<Bytes> {
    None
}

/// A model file's triangles and rig: a loaded model keeps its vertices on the
/// GPU only. `None` for a file that can't be read or decoded, as the loader's
/// workers survive a decoder that crashes.
fn read_model(path: &str) -> Option<Rc<Model>> {
    let model = std::panic::catch_unwind(|| decode_model(path)).ok()??;
    (!model.meshes.is_empty()).then(|| Rc::new(model))
}

fn decode_model(path: &str) -> Option<Model> {
    let mut bytes = read_now(path)?;
    if gltf_externals::is_gltf_json(&bytes) {
        let doc: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        let buffers = doc["buffers"].as_array()?;
        let files = gltf_externals::external_uris(&doc).into_iter().map(|uri| {
            // Its images may stay empty: the decode below leaves them out.
            let data = match buffers.iter().any(|buffer| buffer["uri"] == uri) {
                true => read_now(&gltf_externals::resolve(path, &uri))?.to_vec(),
                false => Vec::new(),
            };
            Some((uri, data))
        });
        let files = files.collect::<Option<_>>()?;
        bytes = Box::new(gltf_externals::pack_glb(doc, &files).ok()?);
    }
    Some(ModelPipeline.decode(&bytes, false))
}

/// The joint transforms a model is drawn with.
fn palette(
    rig: &Skeleton,
    clips: &[Animation],
    pose: &Option<AnimExpr>,
    tts: f32,
) -> Vec<Matrix4<f32>> {
    match pose {
        Some(pose) => rig_skinning_transforms(rig, clips, pose, &mut |_| {}),
        None => default_skinning_transforms(rig, clips, tts),
    }
}

/// Where the skinned shader puts a vertex.
fn posed(v: &VertexPositionTextureSkinned, palette: &[Matrix4<f32>]) -> [f32; 3] {
    let skin = (0..4)
        .filter_map(|i| Some(*palette.get(v.joint_indices[i] as usize)? * v.weights[i]))
        .fold(Matrix4::zero(), |sum, joint| sum + joint);
    let out = skin * v.position.extend(1.0);
    (out.truncate() / out.w).into()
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

/// Where a ray first crosses a terrain, from `near` on. Between two lines of
/// its grid (rows, columns, diagonals) the surface is flat, so the ray's height
/// above it changes sign exactly where they meet: no cracks to slip through.
fn relief(
    o: Vector3<f64>,
    d: Vector3<f64>,
    terrain: &TerrainDescription,
    heights: &HeightmapData,
    near: f64,
) -> Option<f64> {
    let [width, depth] = [terrain.width, terrain.depth].map(f64::from);
    let (low, high) = (terrain.min_height as f64, terrain.max_height as f64);
    // In samples from the first one, which keeps distances along the ray.
    let cells = [heights.width - 1, heights.height - 1].map(f64::from);
    let o = Vector3::new(
        (o.x / width + 0.5) * cells[0],
        o.y,
        (o.z / depth + 0.5) * cells[1],
    );
    let d = Vector3::new(d.x / width * cells[0], d.y, d.z / depth * cells[1]);
    // A little taller than the heights, so a ray starts clear of flat ground.
    let bounds = Aabb::new(
        [0.0, terrain.min_height - 1.0, 0.0],
        [cells[0] as f32, terrain.max_height + 1.0, cells[1] as f32],
    );
    let (enter, exit) = slab(o, d, &bounds)?;
    let above = |t: f64| {
        let p = o + d * t;
        let (x, z) = (p.x.clamp(0.0, cells[0]), p.z.clamp(0.0, cells[1]));
        p.y - (low + heights.height_at(x, z) as f64 * (high - low))
    };
    let mut t = enter.max(near);
    if t > exit {
        return None;
    }
    let mut was = above(t);
    // Per kind of line: where the ray starts, how fast it goes, the next one.
    let mut lines = [(o.x, d.x), (o.z, d.z), (o.x + o.z, d.x + d.z)].map(|(from, speed)| {
        let at = from + speed * t;
        let next = if speed > 0.0 {
            at.floor() + 1.0
        } else {
            at.ceil() - 1.0
        };
        (from, speed, next)
    });
    loop {
        let reach = |(from, speed, next): &(f64, f64, f64)| match *speed == 0.0 {
            true => f64::INFINITY,
            false => (next - from) / speed,
        };
        let next = lines.iter().map(reach).fold(exit, f64::min).max(t);
        let is = above(next);
        // Zero at both ends, the ground is edge-on and draws nothing.
        if was * is <= 0.0 && was != is {
            return Some(t + (next - t) * was / (was - is));
        }
        if next >= exit {
            return None;
        }
        for line in &mut lines {
            if reach(line) <= next {
                line.2 += line.1.signum();
            }
        }
        (t, was) = (next, is);
    }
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

/// What points at the scene.
#[derive(Clone, Copy, Debug)]
pub enum Pointer<'a> {
    /// A surface point: top-left origin, `size` in the same units.
    Screen {
        at: (f32, f32),
        size: (f32, f32),
        /// What the surface shows the frame through, detached or not.
        view: &'a DebugCamera,
    },
    /// A controller: its `aim` and the `head`, relative to the
    /// reference the frame was rendered with. `Input.snapshot`'s are, unless
    /// that reference moved since the sample. A hand or tool
    /// the game draws there can be the `hit`, with the target in `behind`.
    Controller {
        aim: TrackingPose,
        head: TrackingPose,
        /// The camera feed is showing, so a stand-in room isn't drawn.
        feed_composited: bool,
    },
}

impl Pointer<'_> {
    /// A tracked hand's aim in `xr`, or why there is none.
    pub fn from_hand(
        xr: &XrInputSnapshot,
        hand: Hand,
        feed_composited: bool,
    ) -> Result<Pointer<'static>, String> {
        let (name, controller) = match hand {
            Hand::Left => ("left", &xr.left),
            Hand::Right => ("right", &xr.right),
        };
        let aim = controller
            .aim
            .ok_or_else(|| format!("the {name} controller isn't tracked"))?;
        Ok(Pointer::Controller {
            aim,
            head: xr.head.unwrap_or(TrackingPose::IDENTITY),
            feed_composited,
        })
    }
}

/// What a frame was drawn from: what comes after it may change the live model.
pub struct Drawn {
    pub model: Value,
    pub tts: f64,
    pub alpha: f32,
    /// The state frame it showed.
    pub frame: u64,
}

/// `POST /pick`'s answer: what `pointer` is on in the `drawn` frame of the
/// running program.
pub fn pick_drawn(
    drawn: Option<&Drawn>,
    module: &Module,
    session: &Session,
    draw: &str,
    sources: Option<&SourceMap>,
    pointer: Pointer,
) -> Result<Pick, String> {
    let (drawn, sources) = drawn.zip(sources).ok_or("nothing drawn since the last load, reset, seek or rewind")?;
    let args = draw_args(session, draw, drawn.model.clone(), drawn.tts, drawn.alpha);
    let tagged = tagged_frame(module, session, draw, args)
        .map_err(|error| format!("{draw}: {}", error.message))?;
    pick_answer(drawn.frame, pick_json(&tagged, module, sources, pointer, drawn.tts as f32))
}

/// `POST /pick`'s answer from [`pick_json`]'s.
fn pick_answer(frame: u64, source: serde_json::Value) -> Result<Pick, String> {
    if let Some(error) = source["error"].as_str() {
        return Err(error.to_string());
    }
    let hit = &source["hit"];
    let position = <[f32; 3]>::deserialize(&hit["position"]).ok();
    let hit = position.zip(hit["distance"].as_f64()).map(|(position, distance)| PickHit {
        position,
        normal: None,
        distance: distance as f32,
    });
    Ok(Pick {
        frame,
        hit,
        source: Some(source),
    })
}

/// Nearer than this to a controller, what it hits is the hand or tool drawn
/// there (metres).
const HELD: f64 = 0.35;

/// What the user means by aiming a controller: a place, and the project's
/// code that drew it.
#[derive(Clone, Debug, PartialEq)]
pub struct Aimed {
    pub position: [f32; 3],
    pub code: Option<AimedCode>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AimedCode {
    pub shape: String,
    pub within: Option<String>,
    pub file: String,
    pub line: u32,
}

/// What a controller's `pick` is on, past what the hand holds; `None` for the
/// sky. It names no code while something the pick can't test (a model it can't
/// read) might be in front.
pub fn aimed(pick: &Pick) -> Option<Aimed> {
    let source = pick.source.as_ref()?;
    let behind = source["behind"].as_array().into_iter().flatten();
    let mut hits = std::iter::once(&source["hit"]).chain(behind);
    let hit = hits.find(|h| h["distance"].as_f64().is_some_and(|d| d > HELD))?;
    let sure = source["skipped"].as_array().is_none_or(|skipped| skipped.is_empty());
    // Drawn by the engine's own code (`<prelude>/…`), it is the project's call
    // into that.
    let stack = hit["stack"].as_array().into_iter().flatten();
    let site = std::iter::once(&hit["source"]).chain(stack).find_map(|site| {
        let file = site["path"].as_str().filter(|path| !path.starts_with('<'))?;
        Some(AimedCode {
            shape: hit["shape"].as_str()?.to_string(),
            within: site["in"].as_str().map(str::to_string),
            file: file.to_string(),
            line: site["line"].as_u64()? as u32,
        })
    });
    Some(Aimed {
        position: Deserialize::deserialize(&hit["position"]).ok()?,
        code: site.filter(|_| sure),
    })
}

/// [`Pick::source`] for a point of the picture: `source` where the picture's
/// own depth, `seen`, agrees with it. Something drawn in front that the replay
/// can't test must not be passed off as the code behind it.
pub fn source_seen(
    seen: Option<PickHit>,
    frame: u64,
    source: Result<Pick, String>,
) -> serde_json::Value {
    let none = |why: &str| json!({ "hit": null, "error": why });
    let source = match source {
        Ok(pick) if pick.frame != frame => return none("the game moved on; pause it first"),
        Ok(pick) => pick.source.unwrap_or_default(),
        Err(why) => return none(&why),
    };
    let covered = seen.is_some_and(|seen| match source["hit"]["distance"].as_f64() {
        Some(found) => {
            // Room for curved surfaces and the depth buffer's precision; more for
            // terrain, drawn coarser far away, unless it could be a skipped model.
            let tested = source["skipped"].as_array().is_none_or(Vec::is_empty);
            let terrain = tested && source["hit"]["shape"] == "terrain";
            let room = if terrain { 0.2 } else { 0.02 };
            f64::from(seen.distance) < found - (found * room).max(0.05)
        }
        None => true,
    });
    if covered {
        return none("what is drawn there can't be traced to its code");
    }
    source
}

/// What a pointer is on, as JSON: `hit` (nearest, or null), `behind` (what it
/// covers, nearest first) and `skipped` (what this can't test, so might really
/// be in front). `distance` is from the eye, or from the controller. On a 2D
/// `layer`, `position` is in its camera's world, and nothing is in front: 0.
pub fn pick_json(
    tagged: &TaggedFrame,
    module: &Module,
    sources: &SourceMap,
    pointer: Pointer,
    tts: f32,
) -> serde_json::Value {
    let authored: &Camera = &tagged.frame.camera;
    let miss = |error: &str| json!({ "hit": null, "error": error });
    // `ray`, with its near and far, is `None` where only 2D layers can be hit.
    let (camera, from, ray, feed_composited) = match pointer {
        Pointer::Screen { at, size, view } => {
            if !((0.0..size.0).contains(&at.0) && (0.0..size.1).contains(&at.1)) {
                return miss("the point is outside the surface");
            }
            let seen = view.camera(authored);
            let ray = seen.to_world_ray(at.0, at.1, size.0, size.1).map(|ray| {
                // The clip planes are depths along the gaze, not along this ray.
                let gaze = (Vector3::from(seen.target) - Vector3::from(seen.eye)).normalize();
                let direction = Vector3::from(ray.direction).cast::<f64>().expect("finite");
                let slant = gaze.cast::<f64>().expect("finite").dot(direction);
                (ray, seen.near as f64 / slant, seen.far as f64 / slant)
            });
            // The 2D layers draw by their own cameras.
            if ray.is_none() && tagged.frame.sprite_layers.is_empty() {
                return miss("the camera is degenerate");
            }
            (seen.clone(), seen.eye, ray, false)
        }
        Pointer::Controller {
            aim,
            head,
            feed_composited,
        } => {
            let rig = TrackingPose::IDENTITY;
            let Some(hand) = authored.map_tracking_pose(rig, aim) else {
                return miss("the controller's pose is invalid, or the camera is degenerate");
            };
            let ray = WorldRay {
                origin: hand.position,
                direction: hand.forward,
            };
            if authored.map_tracking_pose(rig, head).is_none() {
                return miss("the head's pose is invalid");
            }
            // Billboards turn to the head. The clip planes are the eyes', so they
            // don't bound what a hand points at.
            let viewer = authored.compose_tracked_view(rig, head);
            let ray = Some((ray, 0.0, f64::INFINITY));
            (viewer, hand.position, ray, feed_composited)
        }
    };
    let mut walk = Walk {
        tags: &tagged.tags,
        view: camera.view_matrix(),
        origin: Point3::new(0.0, 0.0, 0.0),
        direction: Vector3::zero(),
        near: 0.0,
        far: f64::INFINITY,
        tts,
        path: Vec::new(),
        facing: false,
        instance: None,
        layer: None,
        hits: Vec::new(),
        skipped: Vec::new(),
        soups: HashMap::new(),
        models: HashMap::new(),
        heightmaps: HashMap::new(),
    };
    if let Some((ray, near, far)) = ray {
        walk.origin = Point3::from(ray.origin).cast::<f64>().expect("finite");
        walk.direction = Vector3::from(ray.direction).cast::<f64>().expect("finite");
        (walk.near, walk.far) = (near, far);
        // The room first, as drawn: it keeps what it ties.
        if let Some(room) = tagged.frame.drawn_stand_in_room(feed_composited) {
            walk.node(room, &Matrix4::identity());
        }
        walk.node(&tagged.frame.scene, &Matrix4::identity());
    }
    walk.hits.sort_by(|a, b| a.distance.total_cmp(&b.distance));
    // Farthest first, so what draws over the rest goes on the end.
    let mut hits = std::mem::take(&mut walk.hits);
    hits.reverse();
    // 2D layers draw over the scene, each in list order with no depth: the
    // last one drawn is on top. They lie on the surface, out of a hand's reach.
    for (i, layer) in tagged.frame.sprite_layers.iter().enumerate() {
        let Pointer::Screen { at, size, view } = pointer else {
            break;
        };
        let camera = view.sprite_cameras().and_then(|cameras| cameras.get(i));
        let camera = camera.unwrap_or(&layer.camera);
        let Some([x, y]) = camera.to_world(at.0, at.1, size.0, size.1) else {
            continue;
        };
        walk.layer = Some(i);
        walk.origin = Point3::new(x as f64, y as f64, 1.0);
        walk.direction = -Vector3::unit_z();
        (walk.near, walk.far) = (0.0, f64::INFINITY);
        walk.node(&layer.scene, &Matrix4::identity());
        hits.append(&mut walk.hits);
    }
    walk.skipped.sort();
    walk.skipped.dedup();
    let names = Names {
        module,
        sources,
        from: Point3::from(from).cast::<f64>().expect("finite"),
    };
    let mut hits = hits.iter().rev();
    let first = hits.next();
    let mut behind: Vec<_> = hits.by_ref().take(4).collect();
    // A drawn hand can be many parts: then the first thing past it as well.
    let held = |hit: &Hit| hit.distance <= HELD;
    if matches!(pointer, Pointer::Controller { .. }) && first.into_iter().chain(behind.iter().copied()).all(held) {
        behind.extend(hits.find(|hit| !held(hit)));
    }
    json!({
        "hit": first.map(|hit| names.hit(hit)),
        "behind": behind.iter().map(|hit| names.hit(hit)).collect::<Vec<_>>(),
        "skipped": walk.skipped,
    })
}

/// Spans to file, line and text.
struct Names<'a> {
    module: &'a Module,
    sources: &'a SourceMap,
    from: Point3<f64>,
}

impl Names<'_> {
    fn hit(&self, hit: &Hit) -> serde_json::Value {
        // The object's own expression: the leaf and what the same call wraps
        // around it, up to where it joins others in a group.
        // A piped call's span is its own step, so the whole pipe is their union.
        let source = hit.tags.first().map(|Tag { call: leaf, .. }| {
            let mut all = leaf.span;
            for Tag { call: tag, .. } in &hit.tags[1..] {
                let same_call = match (&tag.frame, &leaf.frame) {
                    (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                    (a, b) => a.is_none() && b.is_none(),
                };
                if !same_call || tag.groups() || !self.joined(all, tag.span) {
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
            let mut next = tag.call.frame.as_ref();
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
        for Tag { call: tag, .. } in hit.tags.iter().skip(hit.exact as usize) {
            if tag.groups() {
                shared = true;
                continue;
            }
            let mut out = self.at(tag.span);
            out["call"] = json!(tag.path);
            out["shared"] = json!(shared);
            modifiers.push(out);
        }
        // A sprite by its own name, not the quads it draws as.
        let sprite = hit.tags.first().map(|tag| &tag.call).filter(|call| call.whole());
        let shape = sprite.map_or(hit.shape, |call| call.path.trim_start_matches("Sprite."));
        let distance = match hit.layer {
            Some(_) => 0.0,
            None => (hit.point - self.from).magnitude(),
        };
        json!({
            "shape": shape,
            "distance": distance,
            "position": [hit.point.x, hit.point.y, hit.point.z],
            "instance": hit.instance,
            "layer": hit.layer,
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
            // Siblings of a bare entry load as `./trees.fun`.
            "path": file.path.strip_prefix(".").unwrap_or(&file.path),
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
    pointer: Pointer,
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
    let mut out = pick_json(&tagged, &project.module, &project.sources, pointer, tts);
    // By content, not `==`: that compares models by id, and a top-level scene
    // that builds its own model builds a second one here.
    let content = |frame: &Frame| {
        fnv1a(&digesting(|| serde_json::to_vec(frame)).expect("a frame serializes"))
    };
    out["replay_matches"] = json!(frame_value(&drawn).map(content) == Some(content(&tagged.frame)));
    Ok(out)
}
