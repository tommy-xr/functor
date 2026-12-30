//! `GET /physics`: the simulated bodies by the game's tags, and which of them
//! touch ([`crate::bounded_read`]).

use serde::Serialize;

use crate::bounded_read::{bounded_text, Page, PageBuilder, ReadQuery};
use crate::physics::{self, BodyKind, World};

/// `GET /physics`: the world as of its last step, in world units.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PhysicsSummary {
    /// By tag.
    pub bodies: Page<BodySummary>,
    /// Pairs touching now, by tag. One that touched and parted between two
    /// steps is not here: `Physics.events` tells the game of it.
    pub contacts: Page<ContactSummary>,
    /// What a contact does not say, because this read cannot tell.
    pub unsupported: &'static [&'static str],
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct BodySummary {
    pub tag: String,
    #[cfg_attr(feature = "ts", ts(type = r#""dynamic" | "kinematic" | "fixed" | "character""#))]
    pub kind: &'static str,
    /// It detects overlaps and pushes nothing.
    pub sensor: bool,
    pub position: [f32; 3],
    /// Unit quaternion, `[x, y, z, w]`.
    pub rotation: [f32; 4],
    pub velocity: [f32; 3],
    /// A `dynamic` body at rest, which the solver skips until it is disturbed.
    pub sleeping: bool,
    /// Whether a `character` stands on walkable ground.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub grounded: Option<bool>,
}

/// Two bodies that touch, `a` before `b`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ContactSummary {
    pub a: String,
    pub b: String,
    /// One is a sensor: they overlap, and neither is pushed.
    pub sensor: bool,
}

const UNSUPPORTED: &[&str] = &["contacts.point", "contacts.normal", "contacts.impulse"];

/// `limit=`, `tag=ball,flipper`.
pub struct PhysicsQuery {
    tags: Option<Vec<String>>,
    limit: usize,
}

impl PhysicsQuery {
    pub fn parse(query: &str) -> Result<Self, String> {
        let query = ReadQuery::parse(query, &["tag"])?;
        Ok(PhysicsQuery { tags: query.names("tag", &[])?, limit: query.limit()? })
    }
}

/// Answer for the game's world. Runs where the producer does, which owns it.
pub fn of_game(query: &PhysicsQuery) -> PhysicsSummary {
    physics::with_world(physics::DEFAULT_WORLD, |world| summarize(Some(world), query))
        .unwrap_or_else(|| summarize(None, query))
}

/// The bodies and contacts of `world` that `query` asks for; `None` is a game
/// that has simulated nothing.
pub fn summarize(world: Option<&World>, query: &PhysicsQuery) -> PhysicsSummary {
    let asked = |tag: &str| query.tags.as_ref().is_none_or(|tags| tags.iter().any(|wanted| wanted == tag));
    let mut bodies = PageBuilder::new(query.limit);
    let mut contacts = PageBuilder::new(query.limit);
    if let Some(world) = world {
        for body in world.declared_bodies().filter(|body| asked(&body.tag)) {
            let Some((position, rotation)) = world.body_transform(&body.tag) else { continue };
            bodies.push_with(|| BodySummary {
                tag: bounded_text(&body.tag),
                kind: match body.kind {
                    _ if body.character.is_some() => "character",
                    BodyKind::Dynamic => "dynamic",
                    BodyKind::Kinematic => "kinematic",
                    BodyKind::Fixed => "fixed",
                },
                sensor: body.sensor,
                position,
                rotation,
                velocity: world.body_velocity(&body.tag).unwrap_or_default(),
                sleeping: world.is_sleeping(&body.tag),
                grounded: world.grounded(&body.tag),
            });
        }
        for (a, b, sensor) in world.touching() {
            if asked(&a) || asked(&b) {
                contacts.push_with(|| ContactSummary { a: bounded_text(&a), b: bounded_text(&b), sensor });
            }
        }
    }
    PhysicsSummary { bodies: bodies.finish(), contacts: contacts.finish(), unsupported: UNSUPPORTED }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physics::{Body, CharacterSettings, PhysicsScene, Shape};

    fn ball(tag: &str, x: f32) -> Body {
        Body::dynamic(tag.into(), Shape::Sphere { radius: 0.5 }).at([x, 0.45, 0.0])
    }

    fn world(bodies: Vec<Body>) -> World {
        let mut world = World::new([0.0, -9.81, 0.0]);
        world.reconcile(&PhysicsScene::create([0.0, -9.81, 0.0], bodies));
        world.step_fixed();
        world
    }

    fn summary(world: &World, query: &str) -> PhysicsSummary {
        summarize(Some(world), &PhysicsQuery::parse(query).unwrap())
    }

    #[test]
    fn bodies_and_contacts_carry_the_games_tags() {
        let floor = |tag: &str, y| Body::fixed(tag.into(), Shape::Cuboid { extents: [20.0, 1.0, 20.0] }).at([0.0, y, 0.0]);
        let world = world(vec![
            ball("near", 0.0),
            ball("beside", 0.9),
            ball("far", 5.0).at([5.0, 9.0, 0.0]),
            floor("floor", -0.5),
            floor("below", -9.0),
            Body::fixed("goal".into(), Shape::Cuboid { extents: [1.0, 1.0, 1.0] }).at([0.0, 0.0, 0.0]).as_sensor(),
        ]);
        let all = summary(&world, "");
        let tags: Vec<_> = all.bodies.items.iter().map(|body| (body.tag.as_str(), body.kind, body.sensor)).collect();
        assert_eq!(tags, [
            ("below", "fixed", false),
            ("beside", "dynamic", false),
            ("far", "dynamic", false),
            ("floor", "fixed", false),
            ("goal", "fixed", true),
            ("near", "dynamic", false),
        ]);
        // Both floors may be parts of one collider; each is still itself.
        let touching: Vec<_> =
            all.contacts.items.iter().map(|pair| (pair.a.as_str(), pair.b.as_str(), pair.sensor)).collect();
        assert_eq!(touching, [
            ("beside", "floor", false),
            ("beside", "goal", true),
            ("beside", "near", false),
            ("floor", "near", false),
            ("goal", "near", true),
        ]);
        let far = summary(&world, "tag=far");
        assert_eq!((far.bodies.total, far.contacts.total), (1, 0));
        assert!(far.bodies.items[0].velocity[1] < 0.0 && !far.bodies.items[0].sleeping);
        assert_eq!(summary(&world, "tag=near&limit=1").contacts, Page {
            total: 3,
            truncated: true,
            items: vec![ContactSummary { a: "beside".into(), b: "near".into(), sensor: false }],
        });
        assert!(PhysicsQuery::parse("body=near").err().unwrap().contains("limit, tag"));
        assert_eq!(summarize(None, &PhysicsQuery::parse("").unwrap()).bodies.total, 0);
    }

    #[test]
    fn a_character_says_whether_it_stands_and_a_crowd_is_cut() {
        let settings = CharacterSettings { step_height: 0.35, max_slope: 0.8, snap: 0.3, offset: 0.02 };
        let walker = Body::character("hero".into(), Shape::Capsule { half_height: 0.5, radius: 0.3 }, settings);
        let hero = &summary(&world(vec![walker]), "").bodies.items[0];
        assert_eq!((hero.kind, hero.grounded), ("character", Some(false)));
        let crowd = world((0..150).map(|i| ball(&format!("b{i:03}"), i as f32 * 3.0)).collect());
        let bodies = summary(&crowd, "").bodies;
        assert_eq!((bodies.total, bodies.truncated, bodies.items.len()), (150, true, 100));
        assert_eq!(bodies.items[99].tag, "b099");
    }
}
