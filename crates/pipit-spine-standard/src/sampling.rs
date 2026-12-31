//! Optional cursor sampler for isolated looping bone tracks. General mixing,
//! events and timeline side effects remain the responsibility of AnimationState.
use crate::{
    Animation, BoneTimeline as B, Curve, Error, FloatFrame, Skeleton, SkeletonData, SkeletonDataId,
    Timeline, Vec2Frame,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Channel {
    X,
    Y,
    Rotate,
    ScaleX,
    ScaleY,
    ShearX,
    ShearY,
}
#[derive(Clone, Copy)]
struct Key {
    time: f32,
    value: f32,
    curve: Curve,
}
pub(crate) struct Stream {
    pub bone: usize,
    pub channel: Channel,
    keys: Vec<Key>,
    cursor: usize,
}

/// A direct, setup-blended sample for a bone-only track. Compilation rejects
/// unsupported properties rather than accidentally suppressing events/attachments.
pub struct LoopTrack {
    asset: SkeletonDataId,
    duration: f32,
    pub(crate) streams: Vec<Stream>,
}
impl LoopTrack {
    pub fn compile(data: &SkeletonData, animation: &Animation) -> Option<Self> {
        Self::build(data, animation, false)
    }
    pub(crate) fn build(
        data: &SkeletonData,
        animation: &Animation,
        compiled: bool,
    ) -> Option<Self> {
        if animation.skeleton_data_id() != Some(data.id()) {
            return None;
        }
        let mut streams = Vec::new();
        for t in animation.timelines() {
            if compiled && matches!(t, Timeline::Event(_)) {
                continue;
            }
            let Timeline::Bone(b) = t else { return None };
            let bone = b.bone_index();
            let mut push = |channel, keys: Vec<Key>| {
                if keys.is_empty() || keys.windows(2).any(|p| p[0].time >= p[1].time) {
                    return None;
                }
                streams.push(Stream {
                    bone,
                    channel,
                    keys: flatten(&keys, compiled),
                    cursor: 0,
                });
                Some(())
            };
            let single = |frames: &[FloatFrame]| {
                frames
                    .iter()
                    .map(|f| Key {
                        time: f.time,
                        value: f.value,
                        curve: f.curve,
                    })
                    .collect()
            };
            let pair = |frames: &[Vec2Frame], axis: usize| {
                frames
                    .iter()
                    .map(|f| Key {
                        time: f.time,
                        value: [f.x, f.y][axis],
                        curve: f.curve[axis],
                    })
                    .collect()
            };
            use Channel::*;
            match b {
                B::Rotate(t) => push(
                    Rotate,
                    t.frames
                        .iter()
                        .map(|f| Key {
                            time: f.time,
                            value: f.angle,
                            curve: f.curve,
                        })
                        .collect(),
                )?,
                B::Translate(t) => {
                    push(X, pair(&t.frames, 0))?;
                    push(Y, pair(&t.frames, 1))?;
                }
                B::Scale(t) => {
                    push(ScaleX, pair(&t.frames, 0))?;
                    push(ScaleY, pair(&t.frames, 1))?;
                }
                B::Shear(t) => {
                    push(ShearX, pair(&t.frames, 0))?;
                    push(ShearY, pair(&t.frames, 1))?;
                }
                B::TranslateX(t) => push(X, single(&t.frames))?,
                B::TranslateY(t) => push(Y, single(&t.frames))?,
                B::ScaleX(t) => push(ScaleX, single(&t.frames))?,
                B::ScaleY(t) => push(ScaleY, single(&t.frames))?,
                B::ShearX(t) => push(ShearX, single(&t.frames))?,
                B::ShearY(t) => push(ShearY, single(&t.frames))?,
                B::Inherit(_) => return None,
            }
        }
        Some(Self {
            asset: data.id(),
            duration: animation.duration(),
            streams,
        })
    }
    pub fn apply(&mut self, s: &mut Skeleton, time: f32) -> Result<(), Error> {
        if s.data().id() != self.asset {
            return Err(Error::SkeletonDataMismatch {
                context: "LoopTrack",
            });
        }
        let t = if self.duration > 0. {
            time.rem_euclid(self.duration)
        } else {
            time
        };
        for stream in &mut self.streams {
            let i = stream.bone;
            if !s.bones()[i].is_active() {
                continue;
            }
            let setup = &s.data().bones()[i];
            let v = stream.sample(t);
            use Channel::*;
            let value = match stream.channel {
                X => setup.x() + v.unwrap_or(0.),
                Y => setup.y() + v.unwrap_or(0.),
                Rotate => setup.rotation() + v.unwrap_or(0.),
                ScaleX => setup.scale_x() * v.unwrap_or(1.),
                ScaleY => setup.scale_y() * v.unwrap_or(1.),
                ShearX => setup.shear_x() + v.unwrap_or(0.),
                ShearY => setup.shear_y() + v.unwrap_or(0.),
            };
            let b = &mut s.bones_mut()[i];
            match stream.channel {
                X => b.set_x(value),
                Y => b.set_y(value),
                Rotate => b.set_rotation(value),
                ScaleX => b.set_scale_x(value),
                ScaleY => b.set_scale_y(value),
                ShearX => b.set_shear_x(value),
                ShearY => b.set_shear_y(value),
            }
        }
        Ok(())
    }
}
impl Stream {
    fn sample(&mut self, t: f32) -> Option<f32> {
        Self::lookup(&self.keys, &mut self.cursor, t)
    }
    pub fn lane(&self, cursor: &mut usize, t: f32) -> Option<f32> {
        Self::lookup(&self.keys, cursor, t)
    }
    fn lookup(keys: &[Key], cursor: &mut usize, t: f32) -> Option<f32> {
        if t < keys[0].time {
            *cursor = 0;
            return None;
        }
        if t < keys[*cursor].time || keys.get(*cursor + 2).is_some_and(|k| t >= k.time) {
            *cursor = keys.partition_point(|k| k.time <= t).saturating_sub(1);
        } else if keys.get(*cursor + 1).is_some_and(|k| t >= k.time) {
            *cursor += 1;
        }
        let a = keys[*cursor];
        let Some(b) = keys.get(*cursor + 1) else {
            return Some(a.value);
        };
        if a.curve == Curve::Stepped {
            return Some(a.value);
        }
        Some(a.value + (t - a.time) / (b.time - a.time) * (b.value - a.value))
    }
}
// The C++ literals in the first difference are doubles, rounded only on assignment.
fn cpp_samples(start: f32, c1: f32, c2: f32, end: f32) -> [f32; 9] {
    let q = (f64::from(start - c1 * 2. + c2) * 0.03) as f32;
    let third = (f64::from((c1 - c2) * 3. - start + end) * 0.006) as f32;
    let mut second = q * 2. + third;
    let mut first =
        (f64::from(c1 - start) * 0.3 + f64::from(q) + f64::from(third) * 0.16666667) as f32;
    let mut point = start;
    std::array::from_fn(|_| {
        point += first;
        first += second;
        second += third;
        point
    })
}
// Cubic forward differences at 1/10 increments, matching CurveTimeline.
fn samples(start: f32, c1: f32, c2: f32, end: f32) -> [f32; 9] {
    let q = (start - c1 * 2. + c2) * 0.03;
    let third = ((c1 - c2) * 3. - start + end) * 0.006;
    let mut second = q * 2. + third;
    let mut first = (c1 - start) * 0.3 + q + third * (1. / 6.);
    let mut point = start;
    std::array::from_fn(|_| {
        point += first;
        first += second;
        second += third;
        point
    })
}
fn flatten(keys: &[Key], compiled: bool) -> Vec<Key> {
    let mut result = Vec::with_capacity(keys.len());
    for (i, &a) in keys.iter().enumerate() {
        result.push(a);
        if let Curve::Bezier { cx1, cy1, cx2, cy2 } = a.curve
            && let Some(b) = keys.get(i + 1)
        {
            let samples = if compiled { cpp_samples } else { samples };
            let x = samples(a.time, cx1, cx2, b.time);
            let y = samples(a.value, cy1, cy2, b.value);
            let mut last = a.time;
            for (time, value) in x.into_iter().zip(y) {
                if time > last && time < b.time {
                    last = time;
                    result.push(Key {
                        time,
                        value,
                        curve: Curve::Linear,
                    });
                }
            }
        }
    }
    result
}
