//! Acquire body joints in the same rig space as the head and grips.
use functor_runtime_common::{
    BodyFidelity, TrackingPose, XrBodyJoint, XrBodyJoints, XrBodySnapshot,
};
use openxr::{self as xr, sys, sys::FullBodyJointMETA as J, sys::Handle as _};
use std::ptr;
use sys::BodyTrackingFidelityMETA as Fidelity;

pub struct BodyTracker {
    ext: xr::raw::BodyTrackingFB,
    tracker: sys::BodyTrackerFB,
    report_fidelity: bool,
    last: Option<(sys::Result, bool, Fidelity)>,
    joints: Vec<sys::BodyJointLocationFB>,
}

impl Drop for BodyTracker {
    fn drop(&mut self) {
        unsafe {
            (self.ext.destroy_body_tracker)(self.tracker);
        }
    }
}

impl BodyTracker {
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

    pub fn sample(
        &mut self,
        stage: &xr::Space,
        time: xr::Time,
        reference: TrackingPose,
    ) -> Option<Box<XrBodySnapshot>> {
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
        let state = (result, active, status.fidelity);
        if self.last != Some(state) {
            let legs = &joints[J::LEFT_UPPER_LEG.into_raw() as usize..];
            let count = |flag| {
                legs.iter()
                    .filter(|j| j.location_flags.contains(flag))
                    .count()
            };
            log::info!("body: locate {result:?}, active={active}, fidelity={:?}, confidence={}, leg positions valid={} tracked={}",
                status.fidelity, data.confidence, count(xr::SpaceLocationFlags::POSITION_VALID), count(xr::SpaceLocationFlags::POSITION_TRACKED));
            self.last = Some(state);
        }
        if !active {
            return None;
        }

        // Map by semantic joint, keeping the vendor's numeric order private.
        let joint = |id: J| relative_joint(joints[id.into_raw() as usize], reference);
        Some(Box::new(XrBodySnapshot {
            confidence: data.confidence,
            fidelity: match status.fidelity {
                Fidelity::HIGH => BodyFidelity::High,
                Fidelity::LOW => BodyFidelity::Low,
                _ => BodyFidelity::Unknown,
            },
            joints: XrBodyJoints {
                root: joint(J::ROOT),
                hips: joint(J::HIPS),
                spine_lower: joint(J::SPINE_LOWER),
                spine_middle: joint(J::SPINE_MIDDLE),
                spine_upper: joint(J::SPINE_UPPER),
                chest: joint(J::CHEST),
                neck: joint(J::NECK),
                head: joint(J::HEAD),
                left_shoulder: joint(J::LEFT_SHOULDER),
                left_scapula: joint(J::LEFT_SCAPULA),
                left_upper_arm: joint(J::LEFT_ARM_UPPER),
                left_elbow: joint(J::LEFT_ARM_LOWER),
                left_wrist_twist: joint(J::LEFT_HAND_WRIST_TWIST),
                right_shoulder: joint(J::RIGHT_SHOULDER),
                right_scapula: joint(J::RIGHT_SCAPULA),
                right_upper_arm: joint(J::RIGHT_ARM_UPPER),
                right_elbow: joint(J::RIGHT_ARM_LOWER),
                right_wrist_twist: joint(J::RIGHT_HAND_WRIST_TWIST),
                left_palm: joint(J::LEFT_HAND_PALM),
                left_wrist: joint(J::LEFT_HAND_WRIST),
                left_thumb_metacarpal: joint(J::LEFT_HAND_THUMB_METACARPAL),
                left_thumb_proximal: joint(J::LEFT_HAND_THUMB_PROXIMAL),
                left_thumb_distal: joint(J::LEFT_HAND_THUMB_DISTAL),
                left_thumb_tip: joint(J::LEFT_HAND_THUMB_TIP),
                left_index_metacarpal: joint(J::LEFT_HAND_INDEX_METACARPAL),
                left_index_proximal: joint(J::LEFT_HAND_INDEX_PROXIMAL),
                left_index_intermediate: joint(J::LEFT_HAND_INDEX_INTERMEDIATE),
                left_index_distal: joint(J::LEFT_HAND_INDEX_DISTAL),
                left_index_tip: joint(J::LEFT_HAND_INDEX_TIP),
                left_middle_metacarpal: joint(J::LEFT_HAND_MIDDLE_METACARPAL),
                left_middle_proximal: joint(J::LEFT_HAND_MIDDLE_PROXIMAL),
                left_middle_intermediate: joint(J::LEFT_HAND_MIDDLE_INTERMEDIATE),
                left_middle_distal: joint(J::LEFT_HAND_MIDDLE_DISTAL),
                left_middle_tip: joint(J::LEFT_HAND_MIDDLE_TIP),
                left_ring_metacarpal: joint(J::LEFT_HAND_RING_METACARPAL),
                left_ring_proximal: joint(J::LEFT_HAND_RING_PROXIMAL),
                left_ring_intermediate: joint(J::LEFT_HAND_RING_INTERMEDIATE),
                left_ring_distal: joint(J::LEFT_HAND_RING_DISTAL),
                left_ring_tip: joint(J::LEFT_HAND_RING_TIP),
                left_little_metacarpal: joint(J::LEFT_HAND_LITTLE_METACARPAL),
                left_little_proximal: joint(J::LEFT_HAND_LITTLE_PROXIMAL),
                left_little_intermediate: joint(J::LEFT_HAND_LITTLE_INTERMEDIATE),
                left_little_distal: joint(J::LEFT_HAND_LITTLE_DISTAL),
                left_little_tip: joint(J::LEFT_HAND_LITTLE_TIP),
                right_palm: joint(J::RIGHT_HAND_PALM),
                right_wrist: joint(J::RIGHT_HAND_WRIST),
                right_thumb_metacarpal: joint(J::RIGHT_HAND_THUMB_METACARPAL),
                right_thumb_proximal: joint(J::RIGHT_HAND_THUMB_PROXIMAL),
                right_thumb_distal: joint(J::RIGHT_HAND_THUMB_DISTAL),
                right_thumb_tip: joint(J::RIGHT_HAND_THUMB_TIP),
                right_index_metacarpal: joint(J::RIGHT_HAND_INDEX_METACARPAL),
                right_index_proximal: joint(J::RIGHT_HAND_INDEX_PROXIMAL),
                right_index_intermediate: joint(J::RIGHT_HAND_INDEX_INTERMEDIATE),
                right_index_distal: joint(J::RIGHT_HAND_INDEX_DISTAL),
                right_index_tip: joint(J::RIGHT_HAND_INDEX_TIP),
                right_middle_metacarpal: joint(J::RIGHT_HAND_MIDDLE_METACARPAL),
                right_middle_proximal: joint(J::RIGHT_HAND_MIDDLE_PROXIMAL),
                right_middle_intermediate: joint(J::RIGHT_HAND_MIDDLE_INTERMEDIATE),
                right_middle_distal: joint(J::RIGHT_HAND_MIDDLE_DISTAL),
                right_middle_tip: joint(J::RIGHT_HAND_MIDDLE_TIP),
                right_ring_metacarpal: joint(J::RIGHT_HAND_RING_METACARPAL),
                right_ring_proximal: joint(J::RIGHT_HAND_RING_PROXIMAL),
                right_ring_intermediate: joint(J::RIGHT_HAND_RING_INTERMEDIATE),
                right_ring_distal: joint(J::RIGHT_HAND_RING_DISTAL),
                right_ring_tip: joint(J::RIGHT_HAND_RING_TIP),
                right_little_metacarpal: joint(J::RIGHT_HAND_LITTLE_METACARPAL),
                right_little_proximal: joint(J::RIGHT_HAND_LITTLE_PROXIMAL),
                right_little_intermediate: joint(J::RIGHT_HAND_LITTLE_INTERMEDIATE),
                right_little_distal: joint(J::RIGHT_HAND_LITTLE_DISTAL),
                right_little_tip: joint(J::RIGHT_HAND_LITTLE_TIP),
                left_hip: joint(J::LEFT_UPPER_LEG),
                left_knee: joint(J::LEFT_LOWER_LEG),
                left_ankle_twist: joint(J::LEFT_FOOT_ANKLE_TWIST),
                left_ankle: joint(J::LEFT_FOOT_ANKLE),
                left_foot_subtalar: joint(J::LEFT_FOOT_SUBTALAR),
                left_foot_transverse: joint(J::LEFT_FOOT_TRANSVERSE),
                left_foot_ball: joint(J::LEFT_FOOT_BALL),
                right_hip: joint(J::RIGHT_UPPER_LEG),
                right_knee: joint(J::RIGHT_LOWER_LEG),
                right_ankle_twist: joint(J::RIGHT_FOOT_ANKLE_TWIST),
                right_ankle: joint(J::RIGHT_FOOT_ANKLE),
                right_foot_subtalar: joint(J::RIGHT_FOOT_SUBTALAR),
                right_foot_transverse: joint(J::RIGHT_FOOT_TRANSVERSE),
                right_foot_ball: joint(J::RIGHT_FOOT_BALL),
            },
        }))
    }
}

// Only read components OpenXR marked valid. A missing rotation must not
// hide a valid position, or vice versa.
fn relative_joint(joint: sys::BodyJointLocationFB, reference: TrackingPose) -> XrBodyJoint {
    use xr::SpaceLocationFlags as Flags;
    let flags = joint.location_flags;
    let position = if flags.contains(Flags::POSITION_VALID) {
        let p = joint.pose.position;
        TrackingPose {
            position: [p.x, p.y, p.z],
            ..TrackingPose::IDENTITY
        }
        .relative_to(reference)
        .map(|local| local.position)
    } else {
        None
    };
    let orientation = if flags.contains(Flags::ORIENTATION_VALID) {
        let q = joint.pose.orientation;
        TrackingPose {
            orientation: [q.x, q.y, q.z, q.w],
            ..TrackingPose::IDENTITY
        }
        .relative_to(reference)
        .map(|local| local.orientation)
    } else {
        None
    };
    XrBodyJoint {
        position,
        orientation,
        position_tracked: position.is_some() && flags.contains(Flags::POSITION_TRACKED),
        orientation_tracked: orientation.is_some() && flags.contains(Flags::ORIENTATION_TRACKED),
    }
}
