//! Owned messages, not scoped threads: the caller regains the exact same
//! output slabs at each fence. No shared work queue or mutex around poses.
use crate::{
    AnimationEventRecord, CompactMesh, CompactVertex, CompiledLoop, DynamicFrame, Error,
    FrameEvent, Instance, Output, Physics, Skeleton, SkeletonRenderer,
    compact::{Scratch, invalid, pack},
    compiled::Pack,
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
};

pub(crate) struct Solo {
    pub actor: Instance,
    pub physics: bool,
    renderer: SkeletonRenderer,
    mesh: CompactMesh,
    records: Vec<AnimationEventRecord>,
    events: Vec<FrameEvent>,
}
impl Solo {
    pub fn new(plan: &CompiledLoop, phase: f32) -> Result<Self, Error> {
        Ok(Self {
            actor: plan.actor(phase)?,
            physics: plan.physics,
            renderer: SkeletonRenderer::new(plan.atlas.clone()),
            mesh: CompactMesh::default(),
            records: Vec::new(),
            events: Vec::new(),
        })
    }
    pub(crate) fn step(&mut self, dt: f32) -> Result<(), Error> {
        let a = &mut self.actor;
        self.records.clear();
        self.events.clear();
        a.state.update_with_events(dt, &mut self.records);
        a.state
            .try_apply_with_events(&mut a.skeleton, &mut self.records)?;
        self.events
            .extend(self.records.drain(..).map(|e| FrameEvent {
                track: e.track_index,
                event: e.event,
            }));
        a.skeleton.update(dt);
        a.skeleton.update_world_transform(if self.physics {
            Physics::Update
        } else {
            Physics::None
        });
        self.renderer.render(&a.skeleton, &mut a.mesh);
        self.mesh.clear();
        self.mesh.check(a.mesh.vertices.len())?;
        self.mesh
            .vertices
            .extend(a.mesh.vertices.iter().map(|v| CompactVertex {
                pos: v.pos,
                uv: v.uv,
                light: pack(v.color),
                dark: pack(v.dark_color),
            }));
        self.mesh
            .indices
            .extend(a.mesh.indices.iter().map(|i| *i as u16));
        self.mesh.batches.extend_from_slice(&a.mesh.batches);
        Ok(())
    }
}
struct Group {
    plan: Arc<CompiledLoop>,
    pack: Pack,
}
#[derive(Default)]
#[repr(align(128))]
struct Slab {
    groups: Vec<Group>,
    singles: Vec<Solo>,
    scratch: Scratch,
}
impl Slab {
    fn step(&mut self, dt: f32, output: Output) -> Result<(), Error> {
        for g in &mut self.groups {
            g.pack.step(&g.plan, dt, &mut self.scratch, output)?;
        }
        for s in &mut self.singles {
            s.step(dt)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Address {
    worker: usize,
    index: usize,
    lane: Option<usize>,
}
struct Job {
    slab: Box<Slab>,
    delta: f32,
    output: Output,
    error: Option<Error>,
}
struct Worker {
    tx: SyncSender<Option<Job>>,
    rx: Receiver<Job>,
    handle: Option<JoinHandle<()>>,
    ready: Arc<AtomicBool>,
}
/// Optional per-thread profiling hook. Must invoke its argument exactly once.
pub type Measure = fn(&mut dyn FnMut());
impl Worker {
    fn new(measure: Measure) -> Self {
        let (tx, receive) = mpsc::sync_channel::<Option<Job>>(1);
        let (send, rx) = mpsc::sync_channel(1);
        let ready = Arc::new(AtomicBool::new(false));
        let signal = ready.clone();
        let handle = thread::spawn(move || {
            while let Ok(Some(mut job)) = receive.recv() {
                measure(&mut || job.error = job.slab.step(job.delta, job.output).err());
                signal.store(true, Ordering::Release);
                if send.send(job).is_err() {
                    break;
                }
            }
        });
        Self {
            tx,
            rx,
            handle: Some(handle),
            ready,
        }
    }
    fn wait(&self) -> Result<Job, Error> {
        for _ in 0..256 {
            if self.ready.load(Ordering::Acquire) {
                break;
            }
            std::hint::spin_loop();
        }
        let job = self.rx.recv().map_err(|_| invalid("worker disconnected"))?;
        self.ready.store(false, Ordering::Relaxed);
        Ok(job)
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.tx.send(None);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Compact is also the fallback for a changing topology in dynamic mode.
pub enum Geometry<'a> {
    Compact(&'a CompactMesh),
    Dynamic(&'a DynamicFrame, &'a [crate::StaticSlot]),
}
impl Geometry<'_> {
    pub fn expand(&self, out: &mut CompactMesh) -> Result<(), Error> {
        match self {
            Self::Compact(m) => {
                out.vertices.clone_from(&m.vertices);
                out.indices.clone_from(&m.indices);
                out.batches.clone_from(&m.batches);
                Ok(())
            }
            Self::Dynamic(d, t) => d.expand(t, out),
        }
    }
}
/// Persistent, fixed assignment. Worker zero runs on the caller. A single
/// thread is a plain loop, with no mailbox traffic.
pub struct ParallelSolver {
    workers: Vec<Worker>,
    slabs: Vec<Option<Box<Slab>>>,
    addresses: Vec<Address>,
    output: Output,
}
impl ParallelSolver {
    pub fn new(
        plan: Arc<CompiledLoop>,
        phases: &[f32],
        threads: usize,
        output: Output,
    ) -> Result<Self, Error> {
        Self::profiled(plan, phases, threads, output, |f| f())
    }
    pub fn profiled(
        plan: Arc<CompiledLoop>,
        phases: &[f32],
        threads: usize,
        output: Output,
        measure: Measure,
    ) -> Result<Self, Error> {
        let mut pool = Self::empty(threads, output, measure)?;
        pool.add(plan, phases, false)?;
        Ok(pool)
    }
    pub(crate) fn empty(threads: usize, output: Output, measure: Measure) -> Result<Self, Error> {
        if threads == 0 {
            return Err(invalid("expected at least one thread"));
        }
        Ok(Self {
            workers: (1..threads).map(|_| Worker::new(measure)).collect(),
            slabs: (0..threads).map(|_| Some(Box::default())).collect(),
            addresses: Vec::new(),
            output,
        })
    }
    pub(crate) fn add(
        &mut self,
        plan: Arc<CompiledLoop>,
        phases: &[f32],
        solo: bool,
    ) -> Result<usize, Error> {
        if phases.iter().any(|t| !t.is_finite() || *t < 0.) {
            return Err(invalid("invalid start time"));
        }
        let first = self.addresses.len();
        let width = if phases.len() >= self.slabs.len() * 64 {
            64
        } else {
            4
        };
        for (n, chunk) in phases.chunks(width).enumerate() {
            let worker = (first / 4 + n) % self.slabs.len();
            let slab = self.slabs[worker]
                .as_mut()
                .ok_or_else(|| invalid("missing slab"))?;
            if (!plan.native && plan.wide_tail() == 0) || solo {
                for &phase in chunk {
                    let index = slab.singles.len();
                    slab.singles.push(Solo::new(&plan, phase)?);
                    self.addresses.push(Address {
                        worker,
                        index,
                        lane: None,
                    });
                }
            } else {
                for group in chunk.chunks(4) {
                    let index = slab.groups.len();
                    let times = std::array::from_fn(|i| group.get(i).copied().unwrap_or(group[0]));
                    slab.groups.push(Group {
                        plan: plan.clone(),
                        pack: Pack::new(&plan, times),
                    });
                    for lane in 0..group.len() {
                        self.addresses.push(Address {
                            worker,
                            index,
                            lane: Some(lane),
                        });
                    }
                }
            }
        }
        Ok(first)
    }
    pub fn step(&mut self, dt: f32) -> Result<(), Error> {
        if !dt.is_finite() || dt < 0. {
            return Err(invalid("invalid dt"));
        }
        for (w, slot) in self.workers.iter().zip(&mut self.slabs[1..]) {
            let slab = slot.take().ok_or_else(|| invalid("missing worker slab"))?;
            w.tx.send(Some(Job {
                slab,
                delta: dt,
                output: self.output,
                error: None,
            }))
            .map_err(|_| invalid("worker stopped"))?;
        }
        let mut result = self.slabs[0]
            .as_mut()
            .ok_or_else(|| invalid("missing slab"))?
            .step(dt, self.output);
        for (w, slot) in self.workers.iter().zip(&mut self.slabs[1..]) {
            let j = w.wait()?;
            *slot = Some(j.slab);
            if let Some(e) = j.error {
                result = Err(e);
            }
        }
        result
    }
    fn item(&self, id: usize) -> (&Slab, Address) {
        let a = self.addresses[id];
        match &self.slabs[a.worker] {
            Some(s) => (s, a),
            None => unreachable!("worker stopped"),
        }
    }
    pub(crate) fn solo_mut(&mut self, id: usize) -> Option<&mut Solo> {
        let a = *self.addresses.get(id)?;
        if a.lane.is_some() {
            return None;
        }
        self.slabs[a.worker].as_mut()?.singles.get_mut(a.index)
    }
    pub fn geometry(&self, id: usize) -> Geometry<'_> {
        let (s, a) = self.item(id);
        let Some(k) = a.lane else {
            return Geometry::Compact(&s.singles[a.index].mesh);
        };
        let g = &s.groups[a.index];
        let f = &g.pack.frames[k];
        match self.output {
            Output::Compact => Geometry::Compact(&f.mesh),
            Output::Dynamic => Geometry::Dynamic(&f.dynamic, g.plan.static_slots()),
        }
    }
    pub fn events(&self, id: usize) -> &[FrameEvent] {
        let (s, a) = self.item(id);
        match a.lane {
            Some(k) => &s.groups[a.index].pack.events[k],
            None => &s.singles[a.index].events,
        }
    }
    pub fn time(&self, id: usize) -> f32 {
        let (s, a) = self.item(id);
        match a.lane {
            Some(k) => s.groups[a.index].pack.times[k],
            None => {
                let state = &s.singles[a.index].actor.state;
                state
                    .track(0)
                    .and_then(|h| h.entry(state))
                    .map_or(0., |e| e.track_time())
            }
        }
    }
    /// Materialize only when a host needs the object model, e.g. bounds queries.
    pub fn skeleton(&self, id: usize) -> Skeleton {
        let (s, a) = self.item(id);
        let Some(k) = a.lane else {
            return s.singles[a.index].actor.skeleton.clone();
        };
        let g = &s.groups[a.index];
        let mut result = g.plan.template.clone();
        result.set_time(g.pack.elapsed);
        for ((b, m), l) in result
            .bones_mut()
            .iter_mut()
            .zip(&g.pack.world)
            .zip(&g.pack.local)
        {
            l.scatter(b, k);
            *b.applied_mut() = *b.pose();
            m.scatter(b, k);
        }
        result
    }
}
