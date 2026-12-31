//! A program has one immutable skin, track signature and attachment layout.
//! Changing any of those is a cold operation; it cannot invalidate a live pack.
use crate::{
    Animation, AnimationStateEvent, Atlas, Error, Instance, LoopTrack, Output, Skeleton,
    SkeletonData, Timeline, UpdateCacheItem as Op,
    compact::{Frame, Layout, Scratch, invalid},
    kernels::{self, Spring},
    sampling::Channel,
    simd::{self, Local, Row},
    world::{self, Wide},
};
use std::{array::from_fn, sync::Arc};
#[derive(Clone)]
pub struct Track {
    pub animation: Arc<Animation>,
    pub alpha: f32,
}
#[derive(Clone, Debug)]
pub struct FrameEvent {
    pub track: usize,
    pub event: AnimationStateEvent,
}
struct Clip {
    track: LoopTrack,
    duration: f32,
    keys: Vec<crate::Event>,
    alpha: f32,
}
pub struct CompiledLoop {
    pub(crate) template: Skeleton,
    pub(crate) atlas: Arc<Atlas>,
    pub(crate) tracks: Vec<Track>,
    pub(crate) layout: Layout,
    clips: Vec<Clip>,
    setup: Vec<Local>,
    pub(crate) native: bool,
    split: Option<crate::segments::Split>,
    pub(crate) physics: bool,
}
impl CompiledLoop {
    pub fn new(
        data: Arc<SkeletonData>,
        atlas: Arc<Atlas>,
        tracks: Vec<Track>,
        skin: Option<&str>,
        y_down: bool,
        physics: bool,
    ) -> Result<Arc<Self>, Error> {
        let mut s = Instance::new(data.clone()).skeleton;
        s.set_y_down(y_down);
        if let Some(name) = skin {
            s.set_skin(name)?;
            s.setup_pose_slots();
        }
        if tracks.is_empty() {
            return Err(invalid("empty loop"));
        }
        let mut clips = Vec::new();
        let mut animated = vec![false; s.bones().len()];
        let mut native = true;
        for (j, t) in tracks.iter().enumerate() {
            if t.animation.skeleton_data_id() != Some(data.id()) {
                return Err(invalid("foreign animation"));
            }
            let Some(mut track) = LoopTrack::build(&data, &t.animation, true) else {
                native = false;
                continue;
            };
            track
                .streams
                .retain(|stream| s.bones()[stream.bone].is_active());
            if (j == 0 && t.alpha != 1.) || !(0.0..=1.0).contains(&t.alpha) {
                native = false;
            }
            for stream in &track.streams {
                animated[stream.bone] = true;
                if j > 0
                    && (!matches!(stream.channel, Channel::X | Channel::Y)
                        || !clips.iter().any(|c: &Clip| {
                            c.track
                                .streams
                                .iter()
                                .any(|v| v.bone == stream.bone && v.channel == stream.channel)
                        }))
                {
                    native = false;
                }
            }
            let mut keys = Vec::new();
            for timeline in t.animation.timelines() {
                if let Timeline::Event(e) = timeline {
                    keys.extend_from_slice(e.events());
                }
            }
            let duration = t.animation.duration();
            if duration <= 0. || !duration.is_finite() {
                native = false;
            }
            clips.push(Clip {
                track,
                duration,
                alpha: t.alpha,
                keys,
            });
        }
        let split = if native && !kernels::eligible(&s, &animated) {
            native = false;
            crate::segments::Split::compile(&s)
        } else {
            None
        };
        let setup = s
            .bones()
            .iter()
            .map(|b| Local {
                x: [b.x(); 4],
                y: [b.y(); 4],
                rotation: [b.rotation(); 4],
                sx: [b.scale_x(); 4],
                sy: [b.scale_y(); 4],
                hx: [b.shear_x(); 4],
                hy: [b.shear_y(); 4],
            })
            .collect();
        let layout = Layout::new(&s, &atlas)?;
        Ok(Arc::new(Self {
            template: s,
            atlas,
            tracks,
            layout,
            clips,
            setup,
            native,
            split,
            physics,
        }))
    }
    /// Number of vectorized FK instructions after a core constraint prefix.
    pub fn wide_tail(&self) -> usize {
        self.split.as_ref().map_or(0, |s| s.tail.len())
    }
    pub fn is_native(&self) -> bool {
        self.native
    }
    pub fn static_slots(&self) -> &[crate::StaticSlot] {
        &self.layout.table
    }
    pub fn has_physics(&self) -> bool {
        self.physics
            && self
                .template
                .physics_constraints()
                .iter()
                .any(|p| p.is_active())
    }
    pub(crate) fn actor(&self, phase: f32) -> Result<Instance, Error> {
        let mut a = Instance::new(self.template.data_arc().clone());
        a.skeleton = self.template.clone();
        for (i, t) in self.tracks.iter().enumerate() {
            let h = a.state.set_animation(i, t.animation.clone(), true)?;
            h.set_alpha(&mut a.state, t.alpha);
            h.set_track_time(&mut a.state, phase);
        }
        Ok(a)
    }
}
impl Clip {
    fn fire(&self, track: usize, prev: f32, now: f32, out: &mut Vec<FrameEvent>) {
        let end = now % self.duration;
        let start = if prev < 0. { -1. } else { prev % self.duration };
        let push = |out: &mut Vec<_>, key: &crate::Event| {
            out.push(FrameEvent {
                track,
                event: AnimationStateEvent::Event(key.clone()),
            })
        };
        if end < start {
            for key in &self.keys {
                if key.time() > start {
                    push(out, key);
                }
            }
        }
        let from = if end < start { -1. } else { start };
        for key in &self.keys {
            if key.time() > from && key.time() <= end && key.time() >= start {
                push(out, key);
            }
        }
        let cycle = (now / self.duration) as i32;
        if cycle > 0 && cycle > (prev / self.duration) as i32 {
            out.push(FrameEvent {
                track,
                event: AnimationStateEvent::Complete,
            });
        }
        if end < start {
            for key in &self.keys {
                if key.time() <= end {
                    push(out, key);
                }
            }
        }
    }
}
pub(crate) struct Pack {
    pub local: Vec<Local>,
    pub world: Vec<Wide>,
    pub frames: [Frame; 4],
    pub events: [Vec<FrameEvent>; 4],
    cursors: Vec<[usize; 4]>,
    springs: Vec<Spring>,
    pub times: Row,
    pub elapsed: f32,
    first: bool,
    bridge: Option<Box<crate::segments::Bridge>>,
}
impl Pack {
    pub fn new(plan: &CompiledLoop, times: Row) -> Self {
        let n = plan.clips.iter().map(|c| c.track.streams.len()).sum();
        let world = (0..plan.setup.len())
            .map(|i| Wide::gather([&plan.template; 4], i))
            .collect();
        Self {
            local: plan.setup.clone(),
            world,
            frames: from_fn(|_| Frame::default()),
            events: from_fn(|_| Vec::new()),
            cursors: vec![[0; 4]; n],
            springs: vec![Spring::default(); plan.template.physics_constraints().len()],
            times,
            elapsed: 0.,
            first: true,
            bridge: plan
                .split
                .as_ref()
                .map(|split| Box::new(crate::segments::Bridge::new(plan, split))),
        }
    }
    fn sample(&mut self, plan: &CompiledLoop, dt: f32) {
        let prev = if self.first { [-1.; 4] } else { self.times };
        self.first = false;
        self.times = self.times.map(|v| v + dt);
        for e in &mut self.events {
            e.clear();
        }
        // Constraints modify applied local rotations. Restore the two affected
        // channels rather than copying the whole setup pose each frame.
        for ik in plan.template.data().ik_constraints() {
            for &j in ik.bones() {
                self.local[j].rotation = plan.setup[j].rotation;
            }
        }
        let mut cursors = self.cursors.iter_mut();
        for (index, c) in plan.clips.iter().enumerate() {
            let times = self.times.map(|t| t % c.duration);
            for (i, out) in self.events.iter_mut().enumerate() {
                c.fire(index, prev[i], self.times[i], out);
            }
            for (stream, cursor) in c.track.streams.iter().zip(&mut cursors) {
                let b = &mut self.local[stream.bone];
                let s = &plan.setup[stream.bone];
                use Channel::*;
                let (dst, setup, scale) = match stream.channel {
                    X => (&mut b.x, s.x, false),
                    Y => (&mut b.y, s.y, false),
                    Rotate => (&mut b.rotation, s.rotation, false),
                    ScaleX => (&mut b.sx, s.sx, true),
                    ScaleY => (&mut b.sy, s.sy, true),
                    ShearX => (&mut b.hx, s.hx, false),
                    ShearY => (&mut b.hy, s.hy, false),
                };
                for i in 0..4 {
                    let value = stream.lane(&mut cursor[i], times[i]);
                    if index != 0 && value.is_none() {
                        continue;
                    }
                    let v = if scale {
                        setup[i] * value.unwrap_or(1.)
                    } else {
                        setup[i] + value.unwrap_or(0.)
                    };
                    dst[i] = if index == 0 {
                        v
                    } else {
                        dst[i] + (v - dst[i]) * c.alpha
                    };
                }
            }
        }
    }
    pub fn step(
        &mut self,
        plan: &CompiledLoop,
        dt: f32,
        scratch: &mut Scratch,
        output: Output,
    ) -> Result<(), Error> {
        self.sample(plan, dt);
        let s = &plan.template;
        let last = self.elapsed;
        self.elapsed += dt;
        if let (Some(bridge), Some(split)) = (&mut self.bridge, &plan.split) {
            bridge.solve(split, plan, &self.local, &mut self.world, dt);
            return scratch.draw(s, &plan.layout, &self.world, &mut self.frames, output);
        }
        for &op in s.update_cache_items() {
            match op {
                Op::Bone(j) => {
                    let b = &s.bones()[j];
                    self.world[j] = simd::fk(
                        self.local[j],
                        b.parent_index().map(|p| self.world[p]),
                        b.inherit(),
                        s.scale_y(),
                    );
                }
                Op::Transform(i) => world::transform([s; 4], i, &mut self.world),
                Op::Ik(i) => kernels::ik(s, i, &mut self.local, &self.world),
                Op::Path(i) => kernels::path(s, i, &mut self.world),
                Op::Physics(i) => {
                    if plan.physics {
                        self.springs[i].update(s, i, &mut self.world, self.elapsed - last);
                    }
                }
                Op::Slider(_) => return Err(invalid("slider requires AnimationState")),
            }
        }
        scratch.draw(s, &plan.layout, &self.world, &mut self.frames, output)
    }
}
