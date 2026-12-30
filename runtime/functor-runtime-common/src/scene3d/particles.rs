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

/// Seconds after which a slide has stopped, to within a millionth.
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

/// The falls between bounces, in order, for one gravity and bounce.
#[derive(Debug, Clone)]
struct Track {
    gravity: f32,
    bounce: f32,
    legs: Vec<Leg>,
    /// The last leg is a slide, stopped here: when, where and turned how.
    rest: Option<(f32, Vector3<f32>, Quaternion<f32>)>,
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
            (1.0 - (-motion.drag * age).exp()) / motion.drag
        } else {
            age
        };
        let (position, mut turn) = match self.floor {
            Some(floor) if self.start.position[1] >= floor - UNDER => {
                let mut track = self.0 .1.borrow_mut();
                let track = match &mut *track {
                    Some(t) if t.gravity == motion.gravity && t.bounce == motion.bounce => t,
                    slot => slot.insert(self.track(floor, motion.gravity, motion.bounce)),
                };
                self.along(track, age, floor)
            }
            _ => {
                let mut p = Vector3::from(self.start.position) + Vector3::from(self.velocity) * far;
                p.y += motion.rise * (age - far) - 0.5 * motion.gravity * age * age;
                (p, self.turn(self.spin * age))
            }
        };
        let mut size = 1.0 + motion.grow * far;
        if motion.shrink > 0.0 {
            size *= (left / motion.shrink).min(1.0);
        }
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

    fn turn(&self, turned: f32) -> Quaternion<f32> {
        let [x, y, z, w] = self.start.rotation;
        let start = Quaternion::new(w, x, y, z);
        if turned == 0.0 {
            start
        } else {
            (start * Quaternion::from_angle_x(Rad(turned))).normalize()
        }
    }

    /// Half its height, as a box of its size turned this far.
    fn half_height(&self, turned: f32) -> f32 {
        // World up in the box's own axes: how much of each side points up.
        let up = self
            .turn(turned)
            .conjugate()
            .rotate_vector(Vector3::unit_y());
        let [x, y, z] = self.start.scale;
        0.5 * ((up.x * x).abs() + (up.y * y).abs() + (up.z * z).abs())
    }

    /// Where on its `track` it is after `age`, and how it is turned.
    fn along(&self, track: &Track, age: f32, floor: f32) -> (Vector3<f32>, Quaternion<f32>) {
        if let Some((_, position, turn)) = track.rest.filter(|(at, ..)| age >= *at) {
            return (position, turn);
        }
        let index = track
            .legs
            .iter()
            .rposition(|leg| leg.from <= age)
            .unwrap_or(0);
        let leg = &track.legs[index];
        let time = age - leg.from;
        if track.rest.is_some() && index + 1 == track.legs.len() {
            return self.slid(leg, time, floor);
        }
        let turned = leg.turned + leg.spin * time;
        let mut position = leg.position + leg.velocity * time;
        position.y -= 0.5 * track.gravity * time * time;
        // Tumbling just off the floor, a corner would dip into it.
        if index > 0 {
            position.y = position.y.max(floor + self.half_height(turned));
        }
        (position, self.turn(turned))
    }

    /// Sliding and rolling to a stop.
    fn slid(&self, leg: &Leg, time: f32, floor: f32) -> (Vector3<f32>, Quaternion<f32>) {
        let slid = (1.0 - (-SLIDE * time).exp()) / SLIDE;
        let turned = leg.turned + slid * leg.spin;
        let mut position = leg.position + leg.velocity * slid;
        position.y = floor + self.half_height(turned);
        (position, self.turn(turned))
    }

    fn track(&self, floor: f32, gravity: f32, bounce: f32) -> Track {
        let mut leg = Leg {
            from: 0.0,
            position: self.start.position.into(),
            velocity: self.velocity.into(),
            turned: 0.0,
            spin: self.spin,
        };
        let mut legs = Vec::new();
        for _ in 0..MAX_BOUNCES {
            // It tumbles as it falls, so the height it lands at is that of its turn then.
            let mut lands = None;
            let mut half = self.half_height(leg.turned);
            for _ in 0..4 {
                lands = fall_time(leg.position.y - floor - half, leg.velocity.y, gravity);
                let Some(time) = lands else { break };
                half = self.half_height(leg.turned + leg.spin * time);
            }
            let Some(time) = lands else {
                legs.push(leg);
                return Track {
                    gravity,
                    bounce,
                    legs,
                    rest: None,
                };
            };
            let mut next = Leg {
                from: leg.from + time,
                position: leg.position + leg.velocity * time,
                velocity: leg.velocity * RUB,
                turned: leg.turned + leg.spin * time,
                spin: leg.spin * RUB,
            };
            next.position.y = floor + half;
            next.velocity.y = bounce * (gravity * time - leg.velocity.y);
            legs.push(std::mem::replace(&mut leg, next));
            if leg.velocity.y < SETTLES {
                break;
            }
        }
        let (position, turn) = self.slid(&leg, STOPPED, floor);
        let rest = Some((leg.from + STOPPED, position, turn));
        legs.push(leg);
        Track {
            gravity,
            bounce,
            legs,
            rest,
        }
    }
}

/// How long until something `above` the ground and rising at `up` meets it.
fn fall_time(above: f32, up: f32, gravity: f32) -> Option<f32> {
    if above <= 0.0 && up <= 0.0 {
        return Some(0.0);
    }
    if gravity <= 0.0 {
        return (up < 0.0).then(|| above / -up);
    }
    Some((up + (up * up + 2.0 * gravity * above).max(0.0).sqrt()) / gravity)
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
        // At rest it lies as its last turn left it.
        let (late, later) = (p.at(14.0, &m).unwrap(), p.at(15.5, &m).unwrap());
        assert_eq!(late, later);
        let q = late.matrix();
        let half = 0.5 * (q.x.y.abs() + q.y.y.abs() + q.z.y.abs());
        assert!((late.position[1] - half).abs() < 1e-4, "{late:?}");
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
            assert_eq!(
                kept.at(clock, &other),
                Particle::from(chip()).at(clock, &other)
            );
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
