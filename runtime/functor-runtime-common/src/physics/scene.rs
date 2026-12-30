//! Declarative physics scene types (docs/physics.md).
//!
//! A [`PhysicsScene`] is the full set of bodies the game wants to exist this
//! frame — what `physicsScape model` will return in Phase 2. Pure, serializable
//! data; it crosses the dylib boundary as JSON (like `AudioScene`), and the
//! per-frame declared-scene history is exactly what a replay re-executes, so
//! these types carry no handles or live state.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::{asset::pipelines::HeightmapData, terrain::TerrainGeometry};

/// Standard gravity, Y-up (the coordinate convention — see CLAUDE.md).
pub const DEFAULT_GRAVITY: [f32; 3] = [0.0, -9.81, 0.0];

/// Collision shape for a body. Deliberately independent of the render-side
/// `scene3d` shapes: physics extents are gameplay data, not visuals.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    /// Box in the body's local axes, given as *full* extents
    /// (width, height, depth).
    Cuboid { extents: [f32; 3] },
    Sphere { radius: f32 },
    /// Capsule along the local Y axis: a segment of `2 * half_height` with
    /// spherical caps of `radius`.
    Capsule {
        half_height: f32,
        radius: f32,
    },
    /// Flat-capped cylinder along the local Y axis, `2 * half_height` tall.
    Cylinder {
        half_height: f32,
        radius: f32,
    },
    /// Several solid shapes as one collider (`Physics.compound`), each at its
    /// own pose in the body's axes. Shared, so re-declaring it is cheap.
    Compound { parts: Arc<[ShapePart]> },
    /// Triangle-mesh surfaces (`Physics.trimesh`), for fixed or kinematic
    /// bodies only. Shared, so re-declaring it is a pointer compare.
    TriMesh { mesh: Arc<super::TriMeshData> },
    /// A fixed terrain surface hydrated from the same descriptor and decoded
    /// samples as `Scene.terrain`. The live adapter decimates oversized
    /// sources into one bounded heightfield collider.
    Heightfield {
        geometry: TerrainGeometry,
        /// `None` while the shell is loading the requested source. Reconcile
        /// keeps any prior live collider, or defers the initial spawn.
        data: Option<Arc<HeightmapData>>,
    },
    /// The room fused from the environment depth (`Physics.fusedRoom`): one
    /// static triangle mesh per chunk, in world space. Empty until the shell
    /// has fused some; resolved when the scene is recorded.
    FusedRoom { room: Arc<super::RoomMeshes> },
}

/// One shape of a [`Shape::Compound`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShapePart {
    pub shape: Shape,
    pub position: [f32; 3],
    /// Unit quaternion, `[x, y, z, w]`.
    pub rotation: [f32; 4],
}

impl Shape {
    /// One convex solid: what can be swept, fused or put in a compound (parry
    /// compounds can't nest a mesh or each other).
    pub fn is_convex(&self) -> bool {
        matches!(
            self,
            Shape::Cuboid { .. } | Shape::Sphere { .. } | Shape::Capsule { .. } | Shape::Cylinder { .. }
        )
    }
}

/// How the body participates in simulation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BodyKind {
    /// Fully simulated: integrates under gravity, forces, and contacts.
    Dynamic,
    /// Position-driven: moved to the declared pose each frame, pushes dynamic
    /// bodies but is not pushed back (the shape `Remote` bodies take).
    Kinematic,
    /// Never moves ("fixed" — `static` is a reserved word). Ground, walls.
    Fixed,
}

/// Who simulates this body (docs/physics.md, Authority + divergence). Inert in
/// Phase 1 — recorded in the declaration so netcode phases can key off it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Authority {
    /// This instance simulates the body.
    Local,
    /// Another instance owns it; the named source drives the declared pose.
    Remote(String),
}

/// One declared body in a [`PhysicsScene`]. `tag` is the cross-frame identity
/// (like an `AudioSource` key): the same tag across frames is the same live
/// body. The divergence rule in `World::reconcile` compares a body against its
/// previous declaration — only *changed* fields are written to the live world,
/// so a dynamic body the game keeps declaring at its spawn pose still falls
/// freely, while declaring a *new* pose teleports it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Body {
    pub tag: String,
    pub kind: BodyKind,
    pub shape: Shape,
    pub position: [f32; 3],
    /// Unit quaternion, `[x, y, z, w]`.
    pub rotation: [f32; 4],
    pub velocity: [f32; 3],
    /// `None` uses Rapier's shape-density default.
    #[serde(default)]
    pub mass: Option<f32>,
    pub friction: f32,
    pub restitution: f32,
    /// Per-second linear velocity decay (rapier `linear_damping`). `0.0` — the
    /// default — is no drag, so existing games are unchanged. Rapier integrates
    /// damping only for `Dynamic` bodies; on a kinematic or fixed body it is
    /// recorded and inert.
    #[serde(default)]
    pub linear_damping: f32,
    /// Per-second angular velocity decay (rapier `angular_damping`). `0.0` —
    /// the default — is no rolling resistance, so existing games are unchanged.
    /// `Dynamic`-only, like `linear_damping`.
    #[serde(default)]
    pub angular_damping: f32,
    /// A sensor detects overlaps but produces no contact forces.
    pub sensor: bool,
    /// Rotation is locked on all three axes: the body translates but never
    /// tips. The character-controller case — an upright capsule that must not
    /// tumble when it lands, scuffs a ledge, or leans on a wall.
    #[serde(default)]
    pub rotation_locked: bool,
    /// Continuous collision detection: a fast body is swept along its step
    /// instead of tested where it lands, so it cannot pass through a thin
    /// surface (a fused room's walls) between two steps.
    #[serde(default)]
    pub continuous: bool,
    pub authority: Authority,
    /// `Some` for a `Physics.character`: a kinematic capsule that
    /// `PhysicsCommand::Move` walks through the world.
    #[serde(default)]
    pub character: Option<CharacterSettings>,
}

/// How a `Physics.character` moves. Read by every move, so changing it
/// takes effect at the next one.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CharacterSettings {
    /// The tallest ledge a move steps up onto, in metres.
    pub step_height: f32,
    /// The steepest walkable slope, in radians: climbed up to it, slid down
    /// past it.
    pub max_slope: f32,
    /// How far down a grounded move follows the ground (stairs, slopes)
    /// instead of stepping off into a fall.
    pub snap: f32,
    /// The gap kept between the capsule and the world.
    pub offset: f32,
}

impl Body {
    fn new(tag: String, kind: BodyKind, shape: Shape) -> Body {
        Body {
            tag,
            kind,
            shape,
            position: [0.0, 0.0, 0.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            velocity: [0.0, 0.0, 0.0],
            mass: None,
            // Rapier's collider defaults.
            friction: 0.5,
            restitution: 0.0,
            linear_damping: 0.0,
            angular_damping: 0.0,
            sensor: false,
            rotation_locked: false,
            continuous: false,
            authority: Authority::Local,
            character: None,
        }
    }

    /// A simulated body (`Local` authority).
    pub fn dynamic(tag: String, shape: Shape) -> Body {
        Body::new(tag, BodyKind::Dynamic, shape)
    }

    /// A position-driven body (the shape `Remote` bodies take).
    pub fn kinematic(tag: String, shape: Shape) -> Body {
        Body::new(tag, BodyKind::Kinematic, shape)
    }

    /// A body that never moves (ground, walls).
    pub fn fixed(tag: String, shape: Shape) -> Body {
        Body::new(tag, BodyKind::Fixed, shape)
    }

    /// A kinematic character moved by `PhysicsCommand::Move`.
    pub fn character(tag: String, shape: Shape, settings: CharacterSettings) -> Body {
        Body {
            character: Some(settings),
            ..Body::kinematic(tag, shape)
        }
    }

    pub fn at(mut self, position: [f32; 3]) -> Body {
        self.position = position;
        self
    }

    /// Orientation as a unit quaternion `[x, y, z, w]`.
    pub fn facing(mut self, rotation: [f32; 4]) -> Body {
        self.rotation = rotation;
        self
    }

    pub fn with_velocity(mut self, velocity: [f32; 3]) -> Body {
        self.velocity = velocity;
        self
    }

    pub fn with_mass(mut self, mass: f32) -> Body {
        self.mass = Some(mass);
        self
    }

    pub fn with_friction(mut self, friction: f32) -> Body {
        self.friction = friction;
        self
    }

    pub fn with_restitution(mut self, restitution: f32) -> Body {
        self.restitution = restitution;
        self
    }

    pub fn with_linear_damping(mut self, damping: f32) -> Body {
        self.linear_damping = damping;
        self
    }

    pub fn with_angular_damping(mut self, damping: f32) -> Body {
        self.angular_damping = damping;
        self
    }

    pub fn as_sensor(mut self) -> Body {
        self.sensor = true;
        self
    }

    /// Lock the body's rotation so it translates but never tips.
    pub fn as_upright(mut self) -> Body {
        self.rotation_locked = true;
        self
    }

    /// Sweep the body along each step (continuous collision detection).
    pub fn as_continuous(mut self) -> Body {
        self.continuous = true;
        self
    }

    pub fn with_authority(mut self, authority: Authority) -> Body {
        self.authority = authority;
        self
    }
}

/// A `Physics.memo` group: fixed/kinematic bodies with ready shapes, sorted
/// by tag with unique tags. Shared, so an unchanged group costs reconcile one
/// pointer compare and the command log one `Arc` per frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BodyGroup {
    /// The memo key: the group's identity across frames.
    pub key: String,
    pub bodies: Arc<[Body]>,
}

impl BodyGroup {
    /// The group's body with `tag`, if any.
    pub fn get(&self, tag: &str) -> Option<&Body> {
        let i = self
            .bodies
            .binary_search_by(|body| body.tag.as_str().cmp(tag))
            .ok()?;
        Some(&self.bodies[i])
    }
}

/// How a [`Blast`]'s impulse fades from its centre (full) to its radius (zero).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Falloff {
    /// `1 - d / r`.
    #[default]
    Linear,
    /// `(1 - d / r)^2`: concentrated near the centre.
    Quadratic,
}

/// A one-shot radial impulse (`Physics.explode`) on every dynamic body whose
/// collider is within `radius` of `center`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Blast {
    pub center: [f32; 3],
    pub radius: f32,
    /// Impulse magnitude (N·s) at the centre, so lighter bodies fly further.
    pub strength: f32,
    pub falloff: Falloff,
    /// Upward bias added to the unit push direction before renormalizing:
    /// 0 is purely radial, 1 lifts a level push to 45°.
    pub lift: f32,
}

/// A persistent box field (`Physics.forceVolume`): every fixed step, each
/// awake dynamic body whose centre of mass is inside gets `force` plus a
/// seeded gust, and loses `drag` of its velocity per second.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ForceVolume {
    /// Seeds the gusts, so each volume and body gusts independently.
    pub tag: String,
    pub center: [f32; 3],
    /// Full world-axis extents.
    pub size: [f32; 3],
    /// Newtons.
    pub force: [f32; 3],
    /// Peak gust per axis, in newtons; 0 is steady.
    pub turbulence: f32,
    /// Per-second linear velocity decay inside the volume, like
    /// `linear_damping` but independent of mass.
    pub drag: f32,
}

/// The full set of bodies the game wants this frame — what `physicsScape model`
/// returns (Phase 2). Reconciled against the live world by `World::reconcile`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhysicsScene {
    pub gravity: [f32; 3],
    pub bodies: Vec<Body>,
    /// `Physics.memo` groups. Reconcile assumes their tags are disjoint from
    /// each other and from `bodies`, and their shapes ready (no pending
    /// heightfield): `Physics.scene` and `Physics.memo` enforce both.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<BodyGroup>,
    /// `Physics.forceVolume` fields, applied every step until undeclared.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub volumes: Vec<ForceVolume>,
}

impl PhysicsScene {
    pub fn create(gravity: [f32; 3], bodies: Vec<Body>) -> PhysicsScene {
        PhysicsScene {
            gravity,
            bodies,
            groups: Vec::new(),
            volumes: Vec::new(),
        }
    }

    /// No bodies, standard gravity.
    pub fn empty() -> PhysicsScene {
        PhysicsScene::create(DEFAULT_GRAVITY, Vec::new())
    }

    /// Resolve shell-owned data — heightmap samples and the fused room — into
    /// the immutable scene that will be recorded and simulated this fixed
    /// frame. Groups hold neither, so they pass through by reference.
    ///
    /// This happens before timeline recording rather than in
    /// `World::reconcile`: replay must consume the exact revision that live
    /// simulation saw, independent of later loads, fusion or hot reloads.
    pub(crate) fn hydrated(&self) -> PhysicsScene {
        let mut scene = self.clone();
        for body in &mut scene.bodies {
            match &mut body.shape {
                Shape::Heightfield { geometry, data } => {
                    crate::terrain::request_heightmap(geometry.source.clone());
                    if let Some(latest) = crate::terrain::hydrated_heightmap(&geometry.source) {
                        *data = Some(latest);
                    }
                }
                Shape::FusedRoom { room } => *room = super::room::fused_room(),
                _ => {}
            }
        }
        scene
    }
}
