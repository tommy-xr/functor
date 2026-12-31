//! `GET /physics`: the simulated bodies by the game's tags, and which of them
//! touch ([`crate::bounded_read`]).

use std::collections::VecDeque;
use std::sync::Arc;

use serde::Serialize;

use crate::bounded_read::{Page, PageBuilder, ReadQuery};
use crate::physics::{self, BodyKind, World};

/// `GET /physics`: the world as of its last step, in world units.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PhysicsSummary {
    /// By tag, whole: it is the body's identity.
    pub bodies: Page<BodySummary>,
    /// The pairs the last step found touching, by tag, of which one is
    /// `dynamic`: the solver pairs no others. One that touched and parted
    /// between two reads is not here.
    pub contacts: Page<ContactSummary>,
    /// Last 64 transitions, newest first, filtered before pagination.
    pub recent: Page<RecentContact>,
    /// Older transitions were evicted before filtering by tag.
    pub history_evicted: bool,
    /// What this read cannot tell.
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

/// Two bodies that touch, `a` before `b`. Solid ones count from just before
/// they meet, as `Physics.events` does.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ContactSummary {
    pub a: String,
    pub b: String,
    /// One is a sensor: they overlap, and neither is pushed.
    pub sensor: bool,
    /// World point with the largest normal impulse, when a solver pair is available.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub point: Option<[f32; 3]>,
    /// World normal at that point, directed from a to b.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub normal: Option<[f32; 3]>,
    /// Normal impulse at that point, in N·s.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub impulse: Option<f32>,
}

impl ContactSummary {
    fn new(world: &World, a: &str, b: &str, sensor: bool, touching: bool) -> Self {
        let sample = if touching && !sensor { world.contact_sample(a, b) } else { None };
        Self {
            a: a.into(), b: b.into(), sensor,
            point: sample.map(|s| s.0),
            normal: sample.map(|s| s.1),
            impulse: sample.map(|s| s.2),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RecentContact {
    /// Fixed physics step, starting at one.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub step: u64,
    pub started: bool,
    /// Stops carry the pair alone. Starts include any available solver details.
    pub contact: ContactSummary,
}

impl RecentContact {
    pub(crate) fn new(world: &World, event: &physics::PhysicsEvent) -> Self {
        let (a, b) = if event.a <= event.b { (&event.a, &event.b) } else { (&event.b, &event.a) };
        Self {
            step: world.frame(),
            started: event.started,
            contact: ContactSummary::new(world, a, b, event.sensor, event.started),
        }
    }
}

// Timeline snapshots share the queue and, after an edit, the unchanged tag strings.
#[derive(Clone, Default)]
pub(crate) struct ContactHistory {
    items: Arc<VecDeque<Arc<RecentContact>>>,
    pub(crate) evicted: bool,
}

impl ContactHistory {
    pub(crate) const LIMIT: usize = 64;

    pub(crate) fn push(&mut self, item: RecentContact) {
        let items = Arc::make_mut(&mut self.items);
        if items.len() == Self::LIMIT {
            items.pop_back();
            self.evicted = true;
        }
        items.push_front(Arc::new(item));
    }
}

const UNSUPPORTED: &[&str] = &[
    "contact details for sensors and pairs without individual solver data",
    "contacts without a dynamic body",
];

/// `limit=`, `tag=ball,flipper`.
#[derive(Clone)]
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
    physics::with_world(physics::DEFAULT_WORLD, |world| summarize(world, query)).expect("the default world always is")
}

/// The bodies and contacts of `world` that `query` asks for.
pub fn summarize(world: &World, query: &PhysicsQuery) -> PhysicsSummary {
    let asked = |tag: &str| query.tags.as_ref().is_none_or(|tags| tags.iter().any(|wanted| wanted == tag));
    let mut bodies = PageBuilder::new(query.limit);
    let mut contacts = PageBuilder::new(query.limit);
    for body in world.declared_bodies().filter(|body| asked(&body.tag)) {
        let Some((position, rotation)) = world.body_transform(&body.tag) else { continue };
        bodies.push_with(|| BodySummary {
            tag: body.tag.clone(),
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
    for (a, b, sensor) in world.touching(asked) {
        contacts.push_with(|| ContactSummary::new(world, a, b, sensor, true));
    }
    let mut recent = PageBuilder::new(query.limit);
    for item in world.history.items.iter() {
        if asked(&item.contact.a) || asked(&item.contact.b) {
            recent.push_with(|| item.as_ref().clone());
        }
    }
    PhysicsSummary {
        bodies: bodies.finish(),
        contacts: contacts.finish(),
        recent: recent.finish(),
        history_evicted: world.history.evicted,
        unsupported: UNSUPPORTED,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physics::{Body, CharacterSettings, PhysicsCommand, PhysicsScene, Shape};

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
        summarize(world, &PhysicsQuery::parse(query).unwrap())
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
            items: vec![all.contacts.items[2].clone()],
        });
        assert!(PhysicsQuery::parse("body=near").err().unwrap().contains("limit, tag"));
        assert_eq!(summary(&World::new([0.0; 3]), "").bodies.total, 0);
    }

    fn pairs(summary: &PhysicsSummary) -> Vec<(&str, &str)> {
        summary.contacts.items.iter().map(|pair| (pair.a.as_str(), pair.b.as_str())).collect()
    }

    fn slab(tag: &str, at: [f32; 3]) -> Body {
        Body::fixed(tag.into(), Shape::Cuboid { extents: [4.0, 1.0, 4.0] }).at(at)
    }

    /// Fixed bodies in one 16 m cell merge into one collider; a contact is still with its own.
    #[test]
    fn merged_floors_are_told_apart_and_forget_a_body_that_left() {
        let floors = [slab("left", [2.0, -0.5, 0.0]), slab("right", [6.0, -0.5, 0.0])];
        let mut world = world([floors.to_vec(), vec![ball("a", 2.0), ball("b", 6.0)]].concat());
        let merged = summary(&world, "");
        assert_eq!(pairs(&merged), [("a", "left"), ("b", "right")]);
        assert_eq!(merged.contacts.items[0].point.unwrap()[0], 2.0);
        assert_eq!(merged.contacts.items[1].point.unwrap()[0], 6.0);
        world.reconcile(&PhysicsScene::create([0.0, -9.81, 0.0], [floors.to_vec(), vec![ball("b", 6.0)]].concat()));
        assert_eq!(pairs(&summary(&world, "")), [("b", "right")], "`a` was despawned, with no step since");
        // `right` leaves the shared collider.
        let mut moving = slab("right", [6.0, -0.5, 0.0]);
        moving.kind = BodyKind::Kinematic;
        world.reconcile(&PhysicsScene::create([0.0, -9.81, 0.0], vec![floors[0].clone(), moving, ball("b", 6.0)]));
        assert_eq!(pairs(&summary(&world, "")), [("b", "right")], "still touching, with no step since");
    }

    #[test]
    fn each_kind_says_how_it_is() {
        let settings = CharacterSettings { step_height: 0.35, max_slope: 0.8, snap: 0.3, offset: 0.02 };
        let capsule = Shape::Capsule { half_height: 0.5, radius: 0.3 };
        let mut world = world(vec![
            slab("floor", [0.0, -0.5, 0.0]),
            slab("goal", [0.0, 0.5, 0.0]).as_sensor(),
            Body::character("hero".into(), capsule, settings).at([-1.5, 0.82, 0.0]),
            Body::kinematic("flipper".into(), Shape::Cuboid { extents: [1.0, 0.2, 1.0] }).at([1.0, 3.0, 0.0]),
            ball("ball", 1.0).at([1.0, 3.55, 0.0]),
        ]);
        assert_eq!(summary(&world, "tag=hero").bodies.items[0].grounded, Some(false));
        world.queue_command(PhysicsCommand::Move { tag: "hero".into(), translation: [0.0, -0.1, 0.0] });
        for _ in 0..180 {
            world.step_frame(crate::physics::FIXED_DT);
        }
        let all = summary(&world, "");
        let states: Vec<_> = (all.bodies.items.iter())
            .map(|body| (body.tag.as_str(), body.kind, body.sleeping, body.grounded))
            .collect();
        assert_eq!(states, [
            ("ball", "dynamic", true, None),
            ("flipper", "kinematic", false, None),
            ("floor", "fixed", false, None),
            ("goal", "fixed", false, None),
            ("hero", "character", false, Some(true)),
        ]);
        // `hero` stands on the floor inside the goal, but none of them is dynamic.
        assert_eq!(pairs(&all), [("ball", "flipper")]);
        assert!(all.contacts.items[0].point.is_some());
        assert!(all.unsupported.contains(&"contacts without a dynamic body"));
    }

    #[test]
    fn a_crowd_is_cut_and_a_tag_never_is() {
        let crowd = world((0..150).map(|i| ball(&format!("b{i:03}"), i as f32 * 3.0)).collect());
        let bodies = summary(&crowd, "").bodies;
        assert_eq!((bodies.total, bodies.truncated, bodies.items.len()), (150, true, 100));
        assert_eq!(bodies.items[99].tag, "b099");
        let long = "x".repeat(300);
        let odd = world(vec![ball(&format!("{long},1"), 0.0), ball(&format!("{long},2"), 0.9)]);
        let found = summary(&odd, &format!("tag={long}%2C2")).bodies;
        let (first, second) = (format!("{long},1"), format!("{long},2"));
        assert_eq!((found.total, &found.items[0].tag), (1, &second));
        assert_eq!(pairs(&summary(&odd, "")), [(first.as_str(), second.as_str())]);
    }

    #[test]
    fn contact_details_follow_sorted_tags_and_skip_sensors() {
        for (name, y) in [("apple", -1.0), ("zebra", 1.0)] {
            let world = world(vec![slab("floor", [0.0, -0.5, 0.0]), ball(name, 0.0)]);
            let data = serde_json::to_value(summary(&world, "")).unwrap();
            let pair = &data["contacts"]["items"][0];
            eprintln!("{pair}");
            assert_eq!(pair["normal"], serde_json::json!([0.0, y, 0.0]));
            assert!(pair["point"][1].as_f64().unwrap().abs() < 0.06);
            assert!(pair["impulse"].as_f64().unwrap() > 0.0);
            assert_eq!(data, serde_json::to_value(summary(&world, "")).unwrap());
        }
        let sensor = world(vec![slab("goal", [0.0, 0.0, 0.0]).as_sensor(), ball("ball", 0.0)]);
        let pair = serde_json::to_value(&summary(&sensor, "").contacts.items[0]).unwrap();
        assert_eq!(pair, serde_json::json!({"a":"ball", "b":"goal", "sensor":true}));
    }

    #[test]
    fn recent_contacts_survive_separation_and_event_drain() {
        let mut w = world(vec![slab("floor", [0.0, -0.5, 0.0]), ball("ball", 0.0)]);
        assert_eq!(w.take_events().len(), 1);
        let saved = w.clone();
        w.queue_command(PhysicsCommand::ApplyImpulse { tag: "ball".into(), impulse: [0.0, 8.0, 0.0] });
        for _ in 0..3 {
            w.step_frame(crate::physics::FIXED_DT);
        }
        assert!(w.take_events().is_empty());
        let data = serde_json::to_value(summary(&w, "tag=ball")).unwrap();
        eprintln!("contacts={} recent={}", data["contacts"], data["recent"]);
        assert_eq!(data["contacts"]["total"], 0);
        let recent = &data["recent"]["items"];
        assert_eq!(recent[0]["started"], false);
        assert!(recent[0]["contact"].get("point").is_none());
        assert_eq!(recent[1]["started"], true);
        assert_eq!(recent[1]["step"], 1);
        assert_eq!(recent[1]["contact"], serde_json::to_value(&summary(&saved, "").contacts.items[0]).unwrap());
        assert_eq!(serde_json::to_value(summary(&saved, "")).unwrap()["recent"]["total"], 1);
        assert_eq!(serde_json::to_value(summary(&w, "tag=other")).unwrap()["recent"]["total"], 0);
        assert_eq!(serde_json::to_value(summary(&w, "limit=1")).unwrap()["recent"]["truncated"], true);
        assert!(!summary(&w, "limit=1").history_evicted);
        w.restore(&saved.snapshot()).unwrap();
        assert_eq!(summary(&w, "").recent.total, 0);
    }

    #[test]
    fn history_eviction_is_independent_of_the_page_limit() {
        let mut bodies = vec![slab("goal", [0.0; 3]).as_sensor()];
        bodies.extend((0..12).map(|i| ball(&format!("b{i}"), 0.0)));
        let mut w = world(bodies);
        let all = summary(&w, "");
        assert!(all.history_evicted);
        assert_eq!(all.recent.total, 64);
        assert!(!all.recent.truncated);
        assert!(all.recent.items.iter().all(|item| item.step == 1));
        let page = summary(&w, "limit=2");
        assert!(page.recent.truncated);
        assert_eq!(page.recent.items, all.recent.items[..2]);
        // A second substep must not copy the undrained first substep again.
        let before = w.history.items.front().unwrap().clone();
        w.step_fixed();
        assert!(w.history.items.iter().any(|item| Arc::ptr_eq(item, &before)));
    }
}
