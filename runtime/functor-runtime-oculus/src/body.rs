//! Local full-body experiment. Only the eye render receives the joints.
use cgmath::{InnerSpace, Matrix4, Quaternion, Rotation, Vector3};
use functor_runtime_common::{
    text_layout::TextLayout, Frame, MaterialDescription, Scene3D, SceneObject, TrackingPose,
};
use openxr::{self as xr, sys, sys::FullBodyJointMETA as J, sys::Handle as _};
use std::ptr;
use sys::BodyTrackingFidelityMETA as Fidelity;

pub struct Probe {
    ext: xr::raw::BodyTrackingFB,
    tracker: sys::BodyTrackerFB,
    report_fidelity: bool,
    last: Option<(sys::Result, bool, Fidelity)>,
    joints: Vec<sys::BodyJointLocationFB>,
}

impl Drop for Probe {
    fn drop(&mut self) {
        unsafe {
            (self.ext.destroy_body_tracker)(self.tracker);
        }
    }
}

impl Probe {
    pub fn new(
        instance: &xr::Instance,
        system: xr::SystemId,
        session: &xr::Session<xr::OpenGlEs>,
        high: bool,
    ) -> Option<Self> {
        let ext = instance.exts().fb_body_tracking?;
        // Extension enumeration alone doesn't establish system support.
        unsafe {
            let fidelity = instance.exts().meta_body_tracking_fidelity.as_ref();
            let mut support = sys::SystemPropertiesBodyTrackingFidelityMETA {
                ty: sys::SystemPropertiesBodyTrackingFidelityMETA::TYPE,
                next: ptr::null_mut(),
                supports_body_tracking_fidelity: false.into(),
            };
            let mut full = sys::SystemPropertiesBodyTrackingFullBodyMETA {
                ty: sys::SystemPropertiesBodyTrackingFullBodyMETA::TYPE,
                next: if fidelity.is_some() {
                    ptr::from_mut(&mut support).cast()
                } else {
                    ptr::null_mut()
                },
                supports_full_body_tracking: false.into(),
            };
            let mut body = sys::SystemBodyTrackingPropertiesFB {
                ty: sys::SystemBodyTrackingPropertiesFB::TYPE,
                next: ptr::from_mut(&mut full).cast(),
                supports_body_tracking: false.into(),
            };
            let mut props = sys::SystemProperties::out(ptr::from_mut(&mut body).cast());
            let result = (instance.fp().get_system_properties)(
                instance.as_raw(),
                system,
                props.as_mut_ptr(),
            );
            if result != sys::Result::SUCCESS {
                log::warn!("body properties: {result:?}");
                return None;
            }
            if !bool::from(body.supports_body_tracking)
                || !bool::from(full.supports_full_body_tracking)
            {
                log::warn!("body: full joint set unavailable");
                return None;
            }
            let info = sys::BodyTrackerCreateInfoFB {
                ty: sys::BodyTrackerCreateInfoFB::TYPE,
                next: ptr::null(),
                body_joint_set: sys::BodyJointSetFB::FULL_BODY_M,
            };
            let mut tracker = sys::BodyTrackerFB::NULL;
            let result = (ext.create_body_tracker)(session.as_raw(), &info, &mut tracker);
            log::info!("body: create full tracker {result:?}");
            if result != sys::Result::SUCCESS {
                return None;
            }
            let fidelity = fidelity.filter(|_| support.supports_body_tracking_fidelity.into());
            if high {
                if let Some(api) = fidelity {
                    let result = (api.request_body_tracking_fidelity)(tracker, Fidelity::HIGH);
                    log::info!("body: request HIGH {result:?}");
                } else {
                    log::warn!("body: fidelity unavailable, keeping default tracking");
                }
            }
            Some(Self {
                report_fidelity: fidelity.is_some(),
                ext,
                tracker,
                last: None,
                joints: vec![Default::default(); J::COUNT.into_raw() as usize],
            })
        }
    }

    pub fn mirror(
        &mut self,
        stage: &xr::Space,
        time: xr::Time,
        reference: TrackingPose,
        frame: &Frame,
    ) -> Frame {
        let info = sys::BodyJointsLocateInfoFB {
            ty: sys::BodyJointsLocateInfoFB::TYPE,
            next: ptr::null(),
            base_space: stage.as_raw(),
            time,
        };
        let joints = &mut self.joints;
        joints.fill(Default::default());
        // A successful request can still yield LOW. Read the actual mode each frame.
        let mut status = sys::BodyTrackingFidelityStatusMETA {
            ty: sys::BodyTrackingFidelityStatusMETA::TYPE,
            next: ptr::null_mut(),
            fidelity: Fidelity::from_raw(0),
        };
        let mut data = sys::BodyJointLocationsFB {
            ty: sys::BodyJointLocationsFB::TYPE,
            next: if self.report_fidelity {
                ptr::from_mut(&mut status).cast()
            } else {
                ptr::null_mut()
            },
            is_active: false.into(),
            confidence: 0.0,
            joint_count: joints.len() as u32,
            joint_locations: joints.as_mut_ptr(),
            skeleton_changed_count: 0,
            time,
        };
        let result = unsafe { (self.ext.locate_body_joints)(self.tracker, &info, &mut data) };
        let active = result == sys::Result::SUCCESS
            && bool::from(data.is_active)
            && data.joint_count as usize == joints.len();
        let mode = match status.fidelity {
            Fidelity::HIGH => "HIGH",
            Fidelity::LOW => "LOW",
            _ => "UNKNOWN",
        };
        let state = (result, active, status.fidelity);
        if self.last != Some(state) {
            let legs = &joints[J::LEFT_UPPER_LEG.into_raw() as usize..];
            let count = |flag| {
                legs.iter()
                    .filter(|j| j.location_flags.contains(flag))
                    .count()
            };
            log::info!("body: locate {result:?}, active={active}, fidelity={mode}, confidence={}, leg positions valid={} tracked={}",
                data.confidence, count(xr::SpaceLocationFlags::POSITION_VALID), count(xr::SpaceLocationFlags::POSITION_TRACKED));
            self.last = Some(state);
        }
        let mut nodes = Vec::with_capacity(45);
        if active && draw(&mut nodes, joints, reference, data.confidence) {
            label(&mut nodes, 1.76, format!("FIDELITY {mode}"), CYAN);
            nodes.push(paint(
                Scene3D::plane().transform(Matrix4::from_scale(12.0)),
                [0.075, 0.11, 0.17],
            ));
        } else {
            nodes.push(frame.scene.clone());
            label(&mut nodes, 1.34, "META   NO BODY SIGNAL".into(), PINK);
        }
        Frame {
            scene: Scene3D {
                obj: SceneObject::Group(nodes),
                xform: Matrix4::from_scale(1.0),
            },
            ..frame.clone()
        }
    }
}

const CYAN: [f32; 3] = [0.14, 0.95, 1.0];
const GOLD: [f32; 3] = [1.0, 0.66, 0.21];
const PINK: [f32; 3] = [1.0, 0.28, 0.52];

fn paint(shape: Scene3D, [r, g, b]: [f32; 3]) -> Scene3D {
    Scene3D {
        obj: SceneObject::Material(MaterialDescription::emissive(r, g, b, 1.0), vec![shape]),
        xform: Matrix4::from_scale(1.0),
    }
}

fn label(nodes: &mut Vec<Scene3D>, y: f32, text: String, color: [f32; 3]) {
    nodes.push(paint(
        Scene3D::text(text, TextLayout::MONO).transform(
            Matrix4::from_translation(Vector3::new(1.65, y, 2.5))
                * Matrix4::from_angle_y(cgmath::Deg(180.0))
                * Matrix4::from_scale(0.052),
        ),
        color,
    ));
}

fn draw(
    nodes: &mut Vec<Scene3D>,
    joints: &[sys::BodyJointLocationFB],
    reference: TrackingPose,
    confidence: f32,
) -> bool {
    let mut valid = 0;
    let mut tracked = 0;
    #[rustfmt::skip]
    let chains: &[&[J]] = &[
        &[J::HEAD, J::NECK, J::CHEST, J::SPINE_MIDDLE, J::HIPS],
        &[J::CHEST, J::LEFT_ARM_UPPER, J::LEFT_ARM_LOWER, J::LEFT_HAND_WRIST, J::LEFT_HAND_PALM],
        &[J::CHEST, J::RIGHT_ARM_UPPER, J::RIGHT_ARM_LOWER, J::RIGHT_HAND_WRIST, J::RIGHT_HAND_PALM],
        &[J::HIPS, J::LEFT_UPPER_LEG, J::LEFT_LOWER_LEG, J::LEFT_FOOT_ANKLE, J::LEFT_FOOT_BALL],
        &[J::HIPS, J::RIGHT_UPPER_LEG, J::RIGHT_LOWER_LEG, J::RIGHT_FOOT_ANKLE, J::RIGHT_FOOT_BALL],
    ];
    for chain in chains {
        let mut prev = None;
        for (k, &id) in chain.iter().enumerate() {
            let joint = joints[id.into_raw() as usize];
            // A position can be valid without a usable orientation. Break the chain on loss.
            let p = joint.pose.position;
            let pose = TrackingPose {
                position: [p.x, p.y, p.z],
                ..TrackingPose::IDENTITY
            };
            let Some(relative) = pose.relative_to(reference).filter(|_| {
                joint
                    .location_flags
                    .contains(xr::SpaceLocationFlags::POSITION_VALID)
            }) else {
                prev = None;
                continue;
            };
            let [x, y, z] = relative.position;
            let at = Vector3::new(-x, y, 2.4 + z);
            if let Some(start) = prev {
                let d: Vector3<f32> = at - start;
                let len = d.magnitude();
                if len > 0.001 {
                    let rot = Quaternion::between_vectors(Vector3::unit_y(), d / len);
                    let transform = Matrix4::from_translation((at + start) * 0.5)
                        * Matrix4::from(rot)
                        * Matrix4::from_nonuniform_scale(0.028, len, 0.028);
                    nodes.push(paint(
                        Scene3D::cylinder().transform(transform),
                        [0.63, 0.73, 0.87],
                    ));
                }
            }
            prev = Some(at);
            // The spine already drew the root of each limb.
            if k == 0 && id != J::HEAD {
                continue;
            }
            let flag = joint
                .location_flags
                .contains(xr::SpaceLocationFlags::POSITION_TRACKED);
            valid += 1;
            tracked += usize::from(flag);
            let color = if !flag {
                PINK
            } else if id.into_raw() >= J::LEFT_UPPER_LEG.into_raw() {
                GOLD
            } else {
                CYAN
            };
            let radius = if id == J::HEAD { 0.105 } else { 0.045 };
            nodes.push(paint(
                Scene3D::sphere()
                    .transform(Matrix4::from_translation(at) * Matrix4::from_scale(radius)),
                color,
            ));
        }
    }
    if valid == 0 {
        return false;
    }
    label(
        nodes,
        1.66,
        format!("META   CONF {:.0}%", confidence * 100.0),
        CYAN,
    );
    label(
        nodes,
        1.56,
        format!("VALID {valid}/21   TRACKED {tracked}"),
        CYAN,
    );
    label(nodes, 1.46, "LEGS ALWAYS INFERRED".into(), GOLD);
    label(nodes, 1.36, "VALID ONLY".into(), PINK);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirror_preserves_side_and_breaks_the_chain_at_a_missing_knee() {
        let mut joints = vec![sys::BodyJointLocationFB::default(); J::COUNT.into_raw() as usize];
        let mut nodes = vec![];
        assert!(!draw(&mut nodes, &joints, TrackingPose::IDENTITY, 0.0));
        assert!(nodes.is_empty());

        for (id, y) in [(J::LEFT_UPPER_LEG, 0.9), (J::LEFT_FOOT_ANKLE, 0.1)] {
            let joint = &mut joints[id.into_raw() as usize];
            joint.location_flags = xr::SpaceLocationFlags::POSITION_VALID;
            joint.pose.position = xr::Vector3f {
                x: -0.2,
                y,
                z: -0.5,
            };
        }
        assert!(draw(&mut nodes, &joints, TrackingPose::IDENTITY, 1.0));
        // Two dots, no connecting bone, then the four status lines.
        assert_eq!(nodes.len(), 6);
        let SceneObject::Material(_, shapes) = &nodes[0].obj else {
            panic!("missing hip")
        };
        let hip = shapes[0].xform.w.truncate();
        assert!((hip - Vector3::new(0.2, 0.9, 1.9)).magnitude() < 1e-5);
    }
}
