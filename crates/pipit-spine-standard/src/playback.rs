use crate::{Animation, AnimationState, Error, Event, MixFrom, Skeleton, TrackEntryHandle};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MixBlend {
    Setup,
    First,
    Replace,
    Add,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MixDirection {
    In,
    Out,
}

/// Mapping of the legacy blend/direction vocabulary onto Spine 4.3's from/add/out.
pub struct Sample {
    pub last_time: f32,
    pub time: f32,
    pub looped: bool,
    pub alpha: f32,
    pub blend: MixBlend,
    pub direction: MixDirection,
}
impl Sample {
    pub fn apply(
        &self,
        animation: &Animation,
        skeleton: &mut Skeleton,
        events: &mut Vec<Event>,
    ) -> Result<(), Error> {
        let from = match self.blend {
            MixBlend::Setup => MixFrom::Setup,
            MixBlend::First => MixFrom::First,
            _ => MixFrom::Current,
        };
        animation.try_apply(
            skeleton,
            self.last_time,
            self.time,
            self.looped,
            Some(events),
            self.alpha,
            from,
            self.blend == MixBlend::Add,
            self.direction == MixDirection::Out,
            false,
        )
    }
}

/// Hold previous continuous properties not keyed by the next animation throughout
/// the fade. In 4.3 the runtime automatically computes hold for shared channels.
/// Empty timelines mark ownership without sampling the previous curve on the
/// incoming clock. The live outgoing entry keeps its time, direction and alpha.
pub fn set_holding_previous(
    state: &mut AnimationState,
    track: usize,
    next: Arc<Animation>,
    looped: bool,
) -> Result<TrackEntryHandle, Error> {
    let Some(previous) = state.track(track).and_then(|h| h.entry(state)) else {
        return state.set_animation(track, next, looped);
    };
    let mut timelines = next.timelines().to_vec();
    for timeline in previous.animation().timelines() {
        if !timeline.is_instant() && !next.has_timeline(timeline.property_ids().as_slice()) {
            let mut marker = timeline.clone();
            clear_keys(&mut marker);
            timelines.push(marker);
        }
    }
    let layered = Animation::from_timelines(
        next.name(),
        next.duration(),
        next.color(),
        timelines,
        next.bones().to_vec(),
        next.skeleton_data_id(),
    );
    state.set_animation(track, layered, looped)
}

// The 4.3 state computes Hold by property ID. Empty continuous timelines
// participate in that calculation but have no keys to apply themselves.
fn clear_keys(timeline: &mut crate::Timeline) {
    use crate::{
        BoneTimeline as B, PathConstraintTimeline as P, PhysicsConstraintTimeline as F,
        Timeline as T,
    };
    match timeline {
        T::Bone(b) => match b {
            B::Rotate(t) => t.frames.clear(),
            B::Translate(t) => t.frames.clear(),
            B::TranslateX(t) => t.frames.clear(),
            B::TranslateY(t) => t.frames.clear(),
            B::Scale(t) => t.frames.clear(),
            B::ScaleX(t) => t.frames.clear(),
            B::ScaleY(t) => t.frames.clear(),
            B::Shear(t) => t.frames.clear(),
            B::ShearX(t) => t.frames.clear(),
            B::ShearY(t) => t.frames.clear(),
            B::Inherit(_) => {}
        },
        T::SlotColor(t) => t.frames.clear(),
        T::SlotAlpha(t) => t.frames.clear(),
        T::SlotRgb(t) => t.frames.clear(),
        T::SlotRgb2(t) => t.frames.clear(),
        T::SlotRgba2(t) => t.frames.clear(),
        T::Deform(t) => t.frames.clear(),
        T::IkConstraint(t) => t.frames.clear(),
        T::TransformConstraint(t) => t.frames.clear(),
        T::PathConstraint(p) => match p {
            P::Position(t) => t.frames.clear(),
            P::Spacing(t) => t.frames.clear(),
            P::Mix(t) => t.frames.clear(),
        },
        T::PhysicsConstraint(
            F::Inertia(t)
            | F::Strength(t)
            | F::Damping(t)
            | F::Mass(t)
            | F::Wind(t)
            | F::Gravity(t)
            | F::Mix(t),
        ) => t.frames.clear(),
        T::SliderTime(t) | T::SliderMix(t) => t.frames.clear(),
        T::Event(_)
        | T::PhysicsReset(_)
        | T::SlotAttachment(_)
        | T::Sequence(_)
        | T::DrawOrder(_)
        | T::DrawOrderFolder(_) => {}
    }
}
