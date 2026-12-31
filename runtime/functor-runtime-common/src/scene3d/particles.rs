//! The motion behind `Scene.particles`: where each particle is, how big and
//! what colour, as a pure function of the clock. Nothing is stepped, so any
//! clock (paused, slowed, rewound) gives the same picture.

use std::cell::RefCell;
use std::rc::Rc;

use cgmath::{InnerSpace, Quaternion, Rad, Rotation, Rotation3, Vector3};

use super::InstanceData;

/// What a list of particles has in common — `Particle.motion` and its builders.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleMotion {
    /// Downward pull, units/s².
    pub gravity: f32,
    /// How fast the throw dies away, per second.
    pub drag: f32,
    /// Upward drift taken up as the throw dies away, units/s.
    pub rise: f32,
    /// Size gained per second at first, as a fraction of the size at birth; slows with `drag`.
    pub grow: f32,
    /// The last fraction of its life over which it shrinks to nothing.
    pub shrink: f32,
    /// Seconds its colour takes to come up from black.
    pub appear: f32,
    /// The colour it goes to over its life, along `left^power`.
    pub fade: Option<([f32; 3], f32)>,
    /// How much of its fall it keeps, upward, on meeting its floor.
    pub bounce: f32,
}

impl Default for ParticleMotion {
    fn default() -> Self {
        ParticleMotion {
            gravity: 0.0,
            drag: 0.0,
            rise: 0.0,
            grow: 0.0,
            shrink: 0.0,
            appear: 0.0,
            fade: None,
            bounce: 0.3,
        }
    }
}

/// One particle as it was born.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleBirth {
    pub start: InstanceData,
    pub velocity: [f32; 3],
    /// Radians a second about its own X axis.
    pub spin: f32,
    /// On the clock `Scene.particles` is given.
    pub born: f64,
    pub life: f32,
    pub floor: Option<f32>,
}

/// A particle, and its way over its floor once that has been worked out: kept
/// with it, so it is worked out once however often its list changes.
#[derive(Debug, Clone)]
pub struct Particle(Rc<(ParticleBirth, RefCell<Option<Track>>)>);

impl From<ParticleBirth> for Particle {
    fn from(birth: ParticleBirth) -> Self {
        Particle(Rc::new((birth, RefCell::new(None))))
    }
}

impl std::ops::Deref for Particle {
    type Target = ParticleBirth;
    fn deref(&self) -> &ParticleBirth {
        &self.0 .0
    }
}

/// Sideways speed and spin kept by each bounce.
const RUB: f32 = 0.55;
/// Per second, how fast sliding and rolling along the floor stop.
const SLIDE: f32 = 36.0;
/// A bounce slower than this, units/s, doesn't leave the floor.
const SETTLES: f32 = 0.2;
/// Born further than this under its floor, it never meets it.
const UNDER: f32 = 0.1;
const MAX_BOUNCES: usize = 16;

/// Seconds after which a slide has stopped, to within a millionth, and it lies flat.
const STOPPED: f32 = 0.4;

/// Free fall from `position` at `from` seconds old, or the slide after the last.
#[derive(Debug, Clone)]
struct Leg {
    from: f32,
    position: Vector3<f32>,
    velocity: Vector3<f32>,
    turned: f32,
    spin: f32,
}

/// The falls between bounces, in order, under one motion.
#[derive(Debug, Clone)]
struct Track {
    motion: ParticleMotion,
    legs: Vec<Leg>,
    /// The last leg is a slide, stopped here: when, where, turned how, and half its height then.
    rest: Option<Rest>,
}

#[derive(Debug, Clone, Copy)]
struct Rest {
    from: f32,
    position: Vector3<f32>,
    turn: Quaternion<f32>,
    half: f32,
    correction: Quaternion<f32>,
}

impl Particle {
    /// Its copy at `clock`; none before it is born or once its life is over.
    pub fn at(&self, clock: f64, motion: &ParticleMotion) -> Option<InstanceData> {
        let age = (clock - self.born) as f32;
        if !(age >= 0.0 && age < self.life) {
            return None;
        }
        let left = 1.0 - age / self.life;
        // Seconds' worth of the throw covered so far.
        let far = if motion.drag > 0.0 {
            -(-motion.drag * age).exp_m1() / motion.drag
        } else {
            age
        };
        let (position, mut turn) = match self.floor {
            Some(floor) if self.start.position[1] >= floor - UNDER => {
                let mut track = self.0 .1.borrow_mut();
                let track = match &mut *track {
                    Some(track) if track.motion.gravity == motion.gravity
                        && track.motion.grow == motion.grow
                        && track.motion.shrink == motion.shrink
                        && track.motion.bounce == motion.bounce => track,
                    slot => slot.insert(self.track(floor, motion)),
                };
                self.along(track, age, floor)
            }
            _ => {
                let mut p = Vector3::from(self.start.position) + Vector3::from(self.velocity) * far;
                p.y += motion.rise * (age - far) - 0.5 * motion.gravity * age * age;
                (p, self.turn(self.spin * age))
            }
        };
        let size = self.size(age, far, motion);
        let mut tint = self.start.tint;
        if let Some((to, power)) = motion.fade {
            let keep = left.powf(power);
            for (channel, to) in tint.iter_mut().zip(to) {
                *channel = to + (*channel - to) * keep;
            }
        }
        if age < motion.appear {
            tint = tint.map(|channel| channel * age / motion.appear);
        }
        if turn.s < 0.0 {
            turn = -turn;
        }
        Some(InstanceData {
            position: position.into(),
            rotation: [turn.v.x, turn.v.y, turn.v.z, turn.s],
            scale: self.start.scale.map(|axis| axis * size),
            tint,
        })
    }

    /// How big it is, against its size at birth.
    fn size(&self, age: f32, far: f32, motion: &ParticleMotion) -> f32 {
        let size = 1.0 + motion.grow * far;
        if motion.shrink > 0.0 {
            size * ((1.0 - age / self.life).max(0.0) / motion.shrink).min(1.0)
        } else {
            size
        }
    }

    fn turn(&self, turned: f32) -> Quaternion<f32> {
        let [x, y, z, w] = self.start.rotation;
        let start = Quaternion::new(w, x, y, z);
        if turned == 0.0 {
            start
        } else {
            (start * Quaternion::from_angle_x(Rad(turned))).normalize()
        }
    }

    /// Half its height, as a box of its size at birth turned by `turn`.
    fn half_height(&self, turn: Quaternion<f32>) -> f32 {
        // World up in the box's own axes: how much of each side points up.
        let up = turn.conjugate().rotate_vector(Vector3::unit_y());
        let [x, y, z] = self.start.scale;
        0.5 * ((up.x * x).abs() + (up.y * y).abs() + (up.z * z).abs())
    }

    /// The nearest turn to `turn` in which it lies on a face, a wide one before a narrow one.
    fn flat(&self, turn: Quaternion<f32>) -> Quaternion<f32> {
        let axes = [Vector3::unit_x(), Vector3::unit_y(), Vector3::unit_z()];
        let up = (0..3)
            .map(|i| {
                (
                    turn.rotate_vector(axes[i]),
                    self.start.scale[i].abs().max(1e-6),
                )
            })
            .max_by(|a, b| (a.0.y.abs() / (a.1 * a.1)).total_cmp(&(b.0.y.abs() / (b.1 * b.1))))
            .map_or(Vector3::unit_y(), |(axis, _)| axis);
        let up = if up.y < 0.0 { -up } else { up };
        (Quaternion::from_arc(up, Vector3::unit_y(), None) * turn).normalize()
    }

    /// Distance per unit velocity after sliding for `time`.
    fn slide(time: f32) -> f32 {
        -(-SLIDE * time).exp_m1() / SLIDE
    }

    /// Where on its `track` it is after `age`, and how it is turned. (A floor
    /// rules out drag, so its throw covers `age`.)
    fn along(&self, track: &Track, age: f32, floor: f32) -> (Vector3<f32>, Quaternion<f32>) {
        let size = self.size(age, age, &track.motion);
        if let Some(mut rest) = track.rest.filter(|rest| age >= rest.from) {
            rest.position.y = floor + size * rest.half;
            return (rest.position, rest.turn);
        }
        let index = track
            .legs
            .iter()
            .rposition(|leg| leg.from <= age)
            .unwrap_or(0);
        let leg = &track.legs[index];
        let time = age - leg.from;
        let slide = track.rest.filter(|_| index + 1 == track.legs.len());
        let (mut position, turn) = if let Some(rest) = slide {
            let slid = Self::slide(time);
            let turn = self.turn(leg.turned + leg.spin * slid);
            let over = (time / STOPPED).min(1.0);
            let turn = turn.slerp(rest.correction * turn, over * over * (3.0 - 2.0 * over));
            (leg.position + leg.velocity * slid, turn)
        } else {
            let turn = self.turn(leg.turned + leg.spin * time);
            (leg.fallen(time, track.motion.gravity), turn)
        };
        // Tumbling just off the floor, a corner would dip into it.
        if slide.is_some() || position.y < floor + size * self.reach() {
            let lowest = floor + size * self.half_height(turn);
            position.y = if slide.is_some() {
                lowest
            } else {
                position.y.max(lowest)
            };
        }
        (position, turn)
    }

    /// How far its corners are from its middle, at its size at birth.
    fn reach(&self) -> f32 {
        0.5 * Vector3::from(self.start.scale).magnitude()
    }

    fn track(&self, floor: f32, motion: &ParticleMotion) -> Track {
        let mut leg = Leg {
            from: 0.0,
            position: self.start.position.into(),
            velocity: self.velocity.into(),
            turned: 0.0,
            spin: self.spin,
        };
        let mut legs = Vec::new();
        for _ in 0..MAX_BOUNCES {
            let Some(time) = self.lands(&leg, floor, motion) else {
                legs.push(leg);
                return Track {
                    motion: motion.clone(),
                    legs,
                    rest: None,
                };
            };
            let (from, turned) = (leg.from + time, leg.turned + leg.spin * time);
            let mut next = Leg {
                from,
                position: leg.fallen(time, motion.gravity),
                velocity: leg.velocity * RUB,
                turned,
                spin: leg.spin * RUB,
            };
            let half = self.half_height(self.turn(turned));
            next.position.y = floor + self.size(from, from, motion) * half;
            next.velocity.y = motion.bounce * (motion.gravity * time - leg.velocity.y);
            legs.push(std::mem::replace(&mut leg, next));
            if leg.velocity.y < SETTLES {
                break;
            }
        }
        // Correct the final roll onto one face. Picking a new face during
        // the slide can snap the box when another face becomes closer.
        let slid = Self::slide(STOPPED);
        let end = self.turn(leg.turned + leg.spin * slid);
        let turn = self.flat(end);
        let rest = Rest {
            from: leg.from + STOPPED,
            position: leg.position + leg.velocity * slid,
            turn,
            half: self.half_height(turn),
            correction: turn * end.conjugate(),
        };
        legs.push(leg);
        Track {
            motion: motion.clone(),
            legs,
            rest: Some(rest),
        }
    }

    /// How long into `leg` it first meets the floor, if it does in its life.
    fn lands(&self, leg: &Leg, floor: f32, motion: &ParticleMotion) -> Option<f32> {
        let end = self.life - leg.from;
        let clear = |time: f32| {
            let age = leg.from + time;
            let half = self.half_height(self.turn(leg.turned + leg.spin * time));
            leg.fallen(time, motion.gravity).y - floor - self.size(age, age, motion) * half
        };
        // With gravity, clamp corners until the apex. Without an apex,
        // sample the rise too, including after a bounce. Skip the instant
        // of takeoff so a shrinking or turning box can lift clear.
        let rising = motion.gravity == 0.0 && leg.velocity.y > 0.0
            && (motion.grow > 0.0 || leg.spin != 0.0);
        let start = if rising {
            0.0
        } else {
            let near = if motion.grow > 0.0 { f32::INFINITY } else { self.reach() };
            leg.falls_to(floor + near, motion.gravity)?
        };
        if start >= end {
            return None;
        }
        if !rising && clear(start) <= 0.0 {
            return Some(start);
        }
        // In steps too short to tumble past a corner, then closing in.
        let step = 0.01_f32
            .max(end / 4000.0)
            .min(0.1 / leg.spin.abs().max(0.001));
        // Bound work for extreme spin, where adding one step can even
        // round back to the same time. Contact is certain by centre crossing.
        let crossing = leg.falls_to(floor, motion.gravity).filter(|&t| t < end);
        let end = crossing.unwrap_or(end);
        if end <= start {
            return None;
        }
        // Keep a half-turn at fine resolution before coarsening. Otherwise
        // every sample can land on the same face (e.g. quarter-turn steps).
        let coarse = ((end - start - 32.0 * step) / 4064.0).max(step);
        let mut before = start;
        for i in 1..=4096 {
            let elapsed = if i <= 32 || coarse == step {
                i as f32 * step
            } else {
                32.0 * step + (i - 32) as f32 * coarse
            };
            let after = (start + elapsed).min(end);
            if after <= before {
                continue;
            }
            if clear(after) <= 0.0 {
                let (mut off, mut on) = (before, after);
                for _ in 0..12 {
                    let middle = 0.5 * (off + on);
                    if clear(middle) > 0.0 {
                        off = middle
                    } else {
                        on = middle
                    }
                }
                return Some(on).filter(|time| *time < self.life - leg.from);
            }
            if after >= end {
                break;
            }
            before = after;
        }
        // A zero-thickness face can round just above the floor at impact.
        crossing
    }
}

impl Leg {
    fn fallen(&self, time: f32, gravity: f32) -> Vector3<f32> {
        let mut position = self.position + self.velocity * time;
        position.y -= 0.5 * gravity * time * time;
        position
    }

    /// How long until it is at or under `height` and not rising.
    fn falls_to(&self, height: f32, gravity: f32) -> Option<f32> {
        let (above, up) = (self.position.y - height, self.velocity.y);
        if gravity <= 0.0 {
            // Even level flight can touch as the box grows or turns.
            if up == 0.0 && above <= 0.0 {
                return Some(0.0);
            }
            return (up < 0.0).then(|| (above / -up).max(0.0));
        }
        let top = (up / gravity).max(0.0);
        let fall = up * up + 2.0 * gravity * above;
        if fall <= 0.0 {
            return Some(top);
        }
        // Whichever form of the root doesn't subtract like from like.
        let time = if up > 0.0 {
            (up + fall.sqrt()) / gravity
        } else {
            2.0 * above / (fall.sqrt() - up)
        };
        Some(time.max(top))
    }
}

/// The copies `Scene.particles` draws at `clock`.
pub fn particles_at(
    clock: f64,
    motion: &ParticleMotion,
    particles: &[Particle],
) -> Vec<InstanceData> {
    particles
        .iter()
        .filter_map(|particle| particle.at(clock, motion))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chip() -> ParticleBirth {
        ParticleBirth {
            start: InstanceData::at([0.0, 1.5, 0.0]).scaled_xyz(0.06, 0.05, 0.02),
            velocity: [1.0, 2.0, -0.5],
            spin: 9.0,
            born: 10.0,
            life: 6.0,
            floor: Some(0.0),
        }
    }
    fn thrown() -> ParticleMotion {
        ParticleMotion {
            gravity: 9.8,
            ..Default::default()
        }
    }
    fn height(p: &Particle, age: f64, m: &ParticleMotion) -> f32 {
        p.at(10.0 + age, m).unwrap().position[1]
    }

    #[test]
    fn it_is_there_only_in_its_life() {
        let (p, m) = (Particle::from(chip()), thrown());
        assert_eq!(p.at(9.99, &m), None);
        assert_eq!(p.at(10.0, &m).unwrap().position, [0.0, 1.5, 0.0]);
        assert!(p.at(15.99, &m).is_some());
        assert_eq!(p.at(16.0, &m), None);
        assert_eq!(p.at(f64::NAN, &m), None);
    }

    #[test]
    fn it_flies_as_thrown() {
        let at = Particle::from(chip()).at(10.4, &thrown()).unwrap();
        for (got, want) in at.position.iter().zip([0.4, 1.5 + 0.8 - 4.9 * 0.16, -0.2]) {
            assert!((got - want).abs() < 1e-3, "{at:?}");
        }
    }

    #[test]
    fn it_bounces_lower_and_comes_to_rest_on_the_floor() {
        let (p, m) = (Particle::from(chip()), thrown());
        let heights: Vec<f32> = (0..600).map(|i| height(&p, i as f64 / 120.0, &m)).collect();
        // Never through the floor, and never a jump: under 6 m/s for a 1/120 s step.
        for pair in heights.windows(2) {
            assert!(pair[1] > 0.009, "{pair:?}");
            assert!((pair[1] - pair[0]).abs() < 0.06, "{pair:?}");
        }
        let peaks: Vec<f32> = heights
            .windows(3)
            .filter(|w| w[1] > w[0] && w[1] >= w[2] && w[1] > 0.06)
            .map(|w| w[1])
            .collect();
        assert!(
            peaks.len() >= 2 && peaks.windows(2).all(|w| w[1] < w[0]),
            "{peaks:?}"
        );
        // At rest it lies still, on one of its faces.
        let (late, later) = (p.at(14.0, &m).unwrap(), p.at(15.5, &m).unwrap());
        assert_eq!(late, later);
        let on = |half: f32| (late.position[1] - half).abs() < 1e-4;
        assert!(on(0.03) || on(0.025) || on(0.01), "{late:?}");
    }

    #[test]
    fn any_clock_gives_the_same_picture() {
        // Rewound, or asked under another motion between, it is where it was.
        let (kept, m) = (Particle::from(chip()), thrown());
        let other = ParticleMotion {
            bounce: 0.8,
            gravity: 3.0,
            ..m.clone()
        };
        for i in (0..60).rev() {
            let clock = 10.0 + i as f64 / 10.0;
            assert_eq!(kept.at(clock, &m), Particle::from(chip()).at(clock, &m));
        }
        for i in (0..60).rev() {
            let clock = 10.0 + i as f64 / 10.0;
            assert_eq!(kept.at(clock, &m), Particle::from(chip()).at(clock, &m));
            assert_eq!(
                kept.at(clock, &other),
                Particle::from(chip()).at(clock, &other)
            );
        }
    }

    /// The biggest step in height over its life, against what its speed allows.
    fn never_jumps(birth: ParticleBirth, m: &ParticleMotion) {
        let p = Particle::from(birth.clone());
        let step = 1.0 / 480.0;
        let at = |i: i32| p.at(birth.born + i as f64 * step, m).unwrap();
        let mut was = at(0);
        for i in 1..(birth.life as f64 / step) as i32 {
            let now = at(i);
            let (from, to) = (was.position[1], now.position[1]);
            assert!(
                (to - from).abs() < 0.05,
                "{from} to {to} at {}: {birth:?}",
                i as f64 * step
            );
            let half = 0.5
                * [now.matrix().x.y, now.matrix().y.y, now.matrix().z.y]
                    .iter()
                    .map(|y| y.abs())
                    .sum::<f32>();
            assert!(to > half - 1e-3, "{to} under {half}: {birth:?}");
            was = now;
        }
    }

    #[test]
    fn long_or_fast_spinning_or_changing_size_it_meets_the_floor_smoothly() {
        let plank = ParticleBirth {
            start: InstanceData::at([0.0, 1.0, 0.0]).scaled_xyz(0.1, 0.1, 1.0),
            velocity: [0.0; 3],
            ..chip()
        };
        for spin in [0.0, 1.0, 9.0, -40.0, 200.0] {
            never_jumps(
                ParticleBirth {
                    spin,
                    ..plank.clone()
                },
                &thrown(),
            );
            for (grow, shrink) in [(0.5, 0.0), (0.0, 0.5), (0.0, 1.0)] {
                never_jumps(
                    ParticleBirth {
                        spin,
                        ..plank.clone()
                    },
                    &ParticleMotion {
                        grow,
                        shrink,
                        ..thrown()
                    },
                );
            }
        }
    }

    #[test]
    fn with_hardly_any_drag_or_gravity_it_flies_as_with_none() {
        let free = Particle::from(ParticleBirth {
            velocity: [1.0, -1.0, 0.0],
            ..chip()
        });
        let least = ParticleMotion {
            gravity: 1e-8,
            ..Default::default()
        };
        let slowed = Particle::from(ParticleBirth {
            floor: None,
            ..(*free).clone()
        });
        let barely = ParticleMotion {
            drag: 1e-8,
            ..Default::default()
        };
        for at in [free.at(11.0, &least), slowed.at(11.0, &barely)] {
            let [x, y, _] = at.unwrap().position;
            assert!((x - 1.0).abs() < 1e-3 && (y - 0.5).abs() < 1e-3, "{x} {y}");
        }
    }

    #[test]
    fn born_under_a_floor_it_falls_on() {
        let p = Particle::from(ParticleBirth {
            floor: Some(3.0),
            ..chip()
        });
        assert!(height(&p, 3.0, &thrown()) < -20.0);
    }

    #[test]
    fn smoke_slows_rises_grows_and_fades() {
        let puff = Particle::from(ParticleBirth {
            start: InstanceData::at([0.0; 3]).tinted([0.5; 3]),
            velocity: [2.0, 0.0, 0.0],
            spin: 0.0,
            born: 0.0,
            life: 4.0,
            floor: None,
        });
        let m = ParticleMotion {
            drag: 2.0,
            rise: 0.1,
            grow: 3.0,
            appear: 0.1,
            fade: Some(([0.0; 3], 1.5)),
            ..Default::default()
        };
        let at = |t: f64| puff.at(t, &m).unwrap();
        assert_eq!(at(0.0).tint, [0.0; 3]);
        assert!(at(0.05).tint[0] < at(0.1).tint[0]);
        assert!(at(3.9).tint[0] < 0.01 && at(1.0).tint[0] > at(2.0).tint[0]);
        // All a throw of 2 at a drag of 2 can cover is 1.
        assert!(at(3.9).position[0] > 0.99 && at(3.9).position[0] < 1.0);
        assert!(at(3.9).position[1] > 0.3 && at(0.1).position[1] < 0.002);
        assert!(at(3.9).scale[0] > 2.4 && at(3.9).scale[0] < 2.5);
    }

    #[test]
    fn sparks_shrink_and_cool() {
        let spark = Particle::from(ParticleBirth {
            life: 0.5,
            floor: None,
            ..chip()
        });
        let m = ParticleMotion {
            shrink: 1.0,
            fade: Some(([1.0, 0.0, 0.0], 1.0)),
            ..Default::default()
        };
        let half = spark.at(10.25, &m).unwrap();
        assert!((half.scale[0] - 0.03).abs() < 1e-5);
        assert_eq!(half.tint, [1.0, 0.5, 0.5]);
        // Shrinking only at the end, it is whole till then.
        let whole = spark
            .at(10.4, &ParticleMotion { shrink: 0.1, ..m })
            .unwrap();
        assert!((whole.scale[0] - 0.06).abs() < 1e-5);
    }

    #[test]
    fn a_level_throw_can_grow_into_contact() {
        let p = Particle::from(ParticleBirth {
            start: InstanceData::at([0.0, 0.6, 0.0]),
            velocity: [1.0, 0.0, 0.0],
            spin: 0.0,
            ..chip()
        });
        let motion = ParticleMotion { grow: 1.0, ..Default::default() };
        let at = |age| p.at(10.0 + age, &motion).unwrap().position[0];
        assert!((at(0.1) - 0.1).abs() < 1e-5);
        assert!(at(1.0) > 0.2 && at(1.0) < 0.25);
        assert_eq!(at(1.0), at(2.0));
    }

    #[test]
    fn growing_and_turning_boxes_settle_without_gravity() {
        for (up, spin, grow) in [
            (0.1, 0.0, 1.0),
            (0.1, std::f32::consts::PI, 0.0),
            (0.0, 256.0 * std::f32::consts::PI, 0.0),
        ] {
            let p = Particle::from(ParticleBirth {
                start: InstanceData::at([0.0, 0.6, 0.0]),
                velocity: [1.0, up, 0.0],
                spin,
                life: 8.0,
                ..chip()
            });
            let motion = ParticleMotion { grow, ..Default::default() };
            let x = |age| p.at(10.0 + age, &motion).unwrap().position[0];
            assert_eq!(x(1.0), x(2.0));
            assert!(x(1.0) < 0.4);
        }
    }

    #[test]
    fn a_turning_corner_cannot_cancel_a_throw() {
        let p = Particle::from(ParticleBirth {
            start: InstanceData::at([0.0, 0.1, 0.0]).scaled_xyz(0.1, 0.1, 1.0),
            velocity: [1.0, 5.0, 0.0],
            spin: 40.0,
            ..chip()
        });
        for grow in [0.0, 0.001] {
            let motion = ParticleMotion { grow, ..thrown() };
            assert!(height(&p, 0.5, &motion) > 1.3);
        }
    }

    #[test]
    fn a_box_born_in_contact_may_lift_off_or_settle() {
        let p = Particle::from(ParticleBirth {
            start: InstanceData::at([0.0, 0.5, 0.0]),
            velocity: [1.0, 0.1, 0.0],
            spin: 0.0,
            ..chip()
        });
        let x = |grow, age| {
            let m = ParticleMotion { grow, ..Default::default() };
            p.at(10.0 + age, &m).unwrap().position[0]
        };
        assert_eq!(x(1.0, 1.0), x(1.0, 2.0));
        assert_eq!(x(0.1, 2.0), 2.0);
    }

    #[test]
    fn a_shrinking_box_can_lift_off_after_a_bounce() {
        let p = Particle::from(ParticleBirth {
            start: InstanceData::at([0.0, 5.25, 0.0]),
            velocity: [1.0, -2.0, 0.0],
            spin: 0.0,
            life: 4.0,
            ..chip()
        });
        let m = ParticleMotion { grow: 2.0, shrink: 1.0, ..Default::default() };
        assert!(height(&p, 3.0, &m) > 1.8);
    }

    #[test]
    fn a_rebounding_box_can_turn_back_into_the_floor() {
        let p = Particle::from(ParticleBirth {
            start: InstanceData::at([0.0, 1.0, 0.0]).scaled_xyz(0.1, 0.1, 1.0),
            velocity: [1.0, -1.5, 0.0],
            spin: 0.5,
            life: 8.0,
            ..chip()
        });
        let m = ParticleMotion { grow: 1.0, ..Default::default() };
        let x = |age| p.at(10.0 + age, &m).unwrap().position[0];
        assert_eq!(x(6.0), x(7.0));
    }

    #[test]
    fn growth_can_outpace_a_rebound() {
        let p = Particle::from(ParticleBirth {
            start: InstanceData::at([0.0, 1.5, 0.0]),
            velocity: [1.0, -1.0, 0.0],
            spin: 0.0,
            ..chip()
        });
        let motion = ParticleMotion { grow: 1.0, ..Default::default() };
        let x = |age| p.at(10.0 + age, &motion).unwrap().position[0];
        assert_eq!(x(2.0), x(3.0));
    }

    #[test]
    fn a_flat_flake_stops_even_if_the_crossing_rounds_up() {
        for i in 1..100 {
            let p = Particle::from(ParticleBirth {
                start: InstanceData::at([0.0, i as f32 / 10.0, 0.0]).scaled_xyz(0.1, 0.0, 0.1),
                velocity: [1.0, 0.0, 0.0],
                spin: 0.0,
                ..chip()
            });
            let x = |age| p.at(10.0 + age, &thrown()).unwrap().position[0];
            assert_eq!(x(4.0), x(5.0));
        }
    }

    #[test]
    fn colour_changes_reuse_the_floor_track() {
        let p = Particle::from(chip());
        p.at(11.0, &thrown()).unwrap();
        let tinted = ParticleMotion {
            fade: Some(([0.1; 3], 2.0)),
            appear: 0.1,
            ..thrown()
        };
        p.at(11.0, &tinted).unwrap();
        assert_eq!(p.0 .1.borrow().as_ref().unwrap().motion, thrown());
    }

    #[test]
    fn extreme_spin_still_reaches_the_floor() {
        let p = Particle::from(ParticleBirth {
            start: InstanceData::at([0.0, 2.0, 0.0]),
            velocity: [0.0, -1.0, 0.0],
            spin: 2_000_000.0,
            life: 5.0,
            ..chip()
        });
        let motion = ParticleMotion { bounce: 0.0, ..Default::default() };
        assert!((height(&p, 3.0, &motion) - 0.5).abs() < 1e-4);
    }

    #[test]
    fn settling_does_not_switch_faces() {
        let p = Particle::from(ParticleBirth {
            start: InstanceData::at([0.0, 0.5, 0.0]).scaled_xyz(1.0, 1.0, 2.0),
            velocity: [0.0; 3],
            spin: 87.0,
            ..chip()
        });
        let rotation = |ms: i32| p.at(10.0 + ms as f64 / 1000.0, &thrown()).unwrap().rotation;
        for ms in 1..400 {
            let dot: f32 = rotation(ms).into_iter().zip(rotation(ms - 1)).map(|(a, b)| a * b).sum();
            assert!(dot.abs() > 0.999, "rotation jumped at {ms} ms");
        }
    }

    #[test]
    fn without_gravity_it_still_meets_the_floor() {
        let p = Particle::from(ParticleBirth {
            velocity: [0.0, -1.0, 0.0],
            spin: 0.0,
            ..chip()
        });
        assert!((height(&p, 1.0, &ParticleMotion::default()) - 0.5).abs() < 1e-5);
        assert!(height(&p, 5.9, &ParticleMotion::default()) >= 0.025);
    }
}
