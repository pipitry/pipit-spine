//! Exact cohorting: only identical immutable programs with identical initial
//! ticks and identical elapsed inputs can share. No nearest-frame rounding.
use crate::{
    CompactMesh, CompiledLoop, Error, FrameEvent, Geometry, Instance, Measure, Output,
    ParallelSolver, Skeleton,
    compact::{invalid, pack},
};
use std::{collections::HashMap, sync::Arc};

/// Post-solve scene transform, not Skeleton::set_scale. In particular,
/// changing the latter can affect physics, paths and inherit modes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Root {
    pub x: f32,
    pub y: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub tint: [f32; 4],
}
impl Default for Root {
    fn default() -> Self {
        Self {
            x: 0.,
            y: 0.,
            scale_x: 1.,
            scale_y: 1.,
            tint: [1.; 4],
        }
    }
}
impl Root {
    pub fn point(self, [x, y]: [f32; 2]) -> [f32; 2] {
        [self.x + self.scale_x * x, self.y + self.scale_y * y]
    }
    pub fn apply(self, s: &mut Skeleton) {
        for b in s.bones_mut() {
            if !b.is_active() {
                continue;
            }
            b.set_a(b.a() * self.scale_x);
            b.set_b(b.b() * self.scale_x);
            b.set_c(b.c() * self.scale_y);
            b.set_d(b.d() * self.scale_y);
            let [x, y] = self.point([b.world_x(), b.world_y()]);
            b.set_world_x(x);
            b.set_world_y(y);
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct InstanceDrawRef {
    pub bucket_mesh_id: usize,
    pub root: Root,
}
#[derive(Clone, Copy, Debug)]
pub enum Phase {
    Tick(u32),
    Continuous(f32),
}
pub struct Spawn {
    pub program: Arc<CompiledLoop>,
    pub phase: Phase,
    pub root: Root,
}
struct Source {
    plan: Arc<CompiledLoop>,
    phase: f32,
    exclusive: bool,
}
pub struct CrowdRuntime {
    pool: ParallelSolver,
    draws: Vec<InstanceDrawRef>,
    sources: Vec<Source>,
    step: f32,
    clocks: Vec<f32>,
    events: Vec<Vec<FrameEvent>>,
    fixed_frames: Option<usize>,
}
impl CrowdRuntime {
    pub fn new(actors: Vec<Spawn>, step: f32, threads: usize) -> Result<Self, Error> {
        Self::profiled(actors, step, threads, |f| f())
    }
    pub fn profiled(
        actors: Vec<Spawn>,
        step: f32,
        threads: usize,
        measure: Measure,
    ) -> Result<Self, Error> {
        if !step.is_finite() || step <= 0. {
            return Err(invalid("invalid fixed step"));
        }
        let mut pool = ParallelSolver::empty(threads, Output::Compact, measure)?;
        let mut draws = Vec::with_capacity(actors.len());
        let mut sources = Vec::with_capacity(actors.len());
        let mut clocks = Vec::with_capacity(actors.len());
        let mut groups = HashMap::new();
        let mut batches = Vec::<(Arc<CompiledLoop>, Vec<f32>, Vec<usize>)>::new();
        let mut plans = HashMap::new();
        for (id, actor) in actors.into_iter().enumerate() {
            let plan = actor.program;
            let key = Arc::as_ptr(&plan);
            let (phase, tick) = match actor.phase {
                Phase::Tick(t) => (t as f32 * step, Some(t)),
                Phase::Continuous(p) => (p, None),
            };
            if !phase.is_finite() || phase < 0. {
                return Err(invalid("invalid phase"));
            }
            let exclusive = plan.has_physics() || tick.is_none();
            let index = *plans.entry(key).or_insert_with(|| {
                batches.push((plan.clone(), Vec::new(), Vec::new()));
                batches.len() - 1
            });
            let (_, phases, ids) = &mut batches[index];
            let mut add = || {
                let n = phases.len();
                phases.push(phase);
                n
            };
            let local = if exclusive {
                add()
            } else {
                *groups.entry((key, tick)).or_insert_with(add)
            };
            ids.push(id);
            draws.push(InstanceDrawRef {
                bucket_mesh_id: local,
                root: actor.root,
            });
            clocks.push(phase);
            sources.push(Source {
                plan,
                phase,
                exclusive,
            });
        }
        for (plan, phases, ids) in batches {
            let base = pool.add(plan, &phases, false)?;
            for i in ids {
                draws[i].bucket_mesh_id += base;
            }
        }
        let events = (0..draws.len()).map(|_| Vec::new()).collect();
        Ok(Self {
            pool,
            draws,
            sources,
            step,
            clocks,
            events,
            fixed_frames: Some(0),
        })
    }
    pub fn draws(&self) -> &[InstanceDrawRef] {
        &self.draws
    }
    pub fn root_mut(&mut self, id: usize) -> &mut Root {
        &mut self.draws[id].root
    }
    pub fn exclusive(&self, id: usize) -> bool {
        self.sources[id].exclusive
    }
    pub fn time(&self, id: usize) -> f32 {
        self.clocks[id]
    }
    pub fn events(&self, id: usize) -> &[FrameEvent] {
        &self.events[id]
    }
    pub fn mesh(&self, bucket: usize) -> &CompactMesh {
        match self.pool.geometry(bucket) {
            Geometry::Compact(m) => m,
            _ => unreachable!("compact crowd"),
        }
    }
    pub fn skeleton(&self, id: usize) -> Skeleton {
        let d = self.draws[id];
        let mut s = self.pool.skeleton(d.bucket_mesh_id);
        d.root.apply(&mut s);
        s
    }
    pub fn expand(&self, id: usize, out: &mut CompactMesh) {
        let d = self.draws[id];
        let local = self.mesh(d.bucket_mesh_id);
        out.clear();
        out.indices.extend_from_slice(&local.indices);
        out.batches.extend_from_slice(&local.batches);
        out.vertices.extend(local.vertices.iter().map(|v| {
            let mut v = *v;
            v.pos = d.root.point(v.pos);
            let light = v.light.to_le_bytes();
            v.light = pack(std::array::from_fn(|i| {
                f32::from(light[i]) / 255. * d.root.tint[i]
            }));
            v
        }));
    }
    /// Cold write barrier. Replay the exact inputs (including spring history and
    /// trackLast) before exposing any mutable state. Never share this actor again.
    pub fn edit(&mut self, id: usize) -> Result<&mut Instance, Error> {
        let index = self.detach(id)?;
        self.pool
            .solo_mut(index)
            .map(|s| &mut s.actor)
            .ok_or_else(|| invalid("missing actor"))
    }
    pub fn set_physics(&mut self, id: usize, on: bool) -> Result<(), Error> {
        let index = self.detach(id)?;
        let s = self
            .pool
            .solo_mut(index)
            .ok_or_else(|| invalid("missing actor"))?;
        s.physics = on;
        Ok(())
    }
    fn detach(&mut self, id: usize) -> Result<usize, Error> {
        let src = &mut self.sources[id];
        let old = self.draws[id].bucket_mesh_id;
        if src.exclusive && self.pool.solo_mut(old).is_some() {
            return Ok(old);
        }
        let new = self.pool.add(src.plan.clone(), &[src.phase], true)?;
        let solo = self
            .pool
            .solo_mut(new)
            .ok_or_else(|| invalid("missing actor"))?;
        for _ in 0..self.fixed_frames.unwrap_or_default() {
            solo.step(self.step)?;
        }
        src.exclusive = true;
        self.draws[id].bucket_mesh_id = new;
        Ok(new)
    }
    pub fn tick(&mut self) -> Result<(), Error> {
        self.advance(self.step)
    }
    pub fn advance(&mut self, dt: f32) -> Result<(), Error> {
        if dt != self.step && self.fixed_frames.is_some() {
            if !dt.is_finite() || dt < 0. {
                return Err(invalid("invalid dt"));
            }
            for id in 0..self.draws.len() {
                self.detach(id)?;
            }
            self.fixed_frames = None;
        }
        self.pool.step(dt)?;
        if let Some(n) = &mut self.fixed_frames {
            *n += 1;
        }
        for ((d, t), events) in self
            .draws
            .iter()
            .zip(&mut self.clocks)
            .zip(&mut self.events)
        {
            *t += dt;
            events.clear();
            let next = self.pool.events(d.bucket_mesh_id);
            if !next.is_empty() {
                events.extend_from_slice(next);
            }
        }
        Ok(())
    }
}
