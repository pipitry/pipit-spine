use crate::{
    AnimationState, AnimationStateData, Atlas, Error, Mesh, Physics, Skeleton, SkeletonData,
    SkeletonRenderer, UpdateCacheItem,
    geometry::Matrix,
    render::Group,
    world::{self, Wide},
};
use std::sync::Arc;

/// Per-instance mutable state. Hosts can freely animate, reskin or seek each lane.
pub struct Instance {
    pub skeleton: Skeleton,
    pub state: AnimationState,
    pub mesh: Mesh,
}
impl Instance {
    pub fn new(data: Arc<SkeletonData>) -> Self {
        let mut skeleton = Skeleton::new(data.clone());
        // BonePose starts with a zero matrix in spine-cpp. Skin-gated bones
        // have no FK instruction until activated, so their initial state is visible.
        for b in skeleton.bones_mut() {
            b.set_a(0.);
            b.set_d(0.);
        }
        Self {
            skeleton,
            state: AnimationState::new(AnimationStateData::new(data)),
            mesh: Mesh::default(),
        }
    }
    pub fn advance(&mut self, delta: f32) -> Result<(), Error> {
        self.state.update(delta);
        self.state.try_apply(&mut self.skeleton)?;
        self.skeleton.update(delta);
        Ok(())
    }
    pub fn step(&mut self, delta: f32, renderer: &mut SkeletonRenderer) -> Result<(), Error> {
        self.advance(delta)?;
        self.skeleton.update_world_transform(Physics::Update);
        renderer.render(&self.skeleton, &mut self.mesh);
        Ok(())
    }
    pub fn reset_physics(&mut self) {
        self.skeleton.update_world_transform(Physics::Reset);
    }
}

/// Snapshot of the active update cache, not a second hierarchy traversal.
pub struct UpdatePlan {
    ops: Box<[UpdateCacheItem]>,
    data: crate::SkeletonDataId,
}
impl UpdatePlan {
    pub fn compile(s: &Skeleton) -> Self {
        Self {
            ops: s.update_cache_items().into(),
            data: s.data().id(),
        }
    }
    pub fn operations(&self) -> &[UpdateCacheItem] {
        &self.ops
    }
    pub fn matches(&self, s: &Skeleton) -> bool {
        self.data == s.data().id() && self.ops.as_ref() == s.update_cache_items()
    }
    pub fn supports_wide(&self, s: &Skeleton) -> bool {
        self.matches(s) && world::supported(s)
    }
}

/// Four independent instances per group, with scalar fallback for different
/// attachments, draw order, topology, or fewer than four remaining instances.
pub struct BatchSolver {
    plan: UpdatePlan,
    group: Group<4>,
    scalar: SkeletonRenderer,
    world: Vec<Wide>,
    wide_world: usize,
    wide_mesh: usize,
}
impl BatchSolver {
    pub fn new(template: &Skeleton, atlas: Arc<Atlas>) -> Self {
        let world = (0..template.bones().len())
            .map(|i| Matrix::gather([template; 4], i))
            .collect();
        Self {
            plan: UpdatePlan::compile(template),
            group: Group::new(atlas.clone()),
            scalar: SkeletonRenderer::new(atlas),
            world,
            wide_world: 0,
            wide_mesh: 0,
        }
    }
    pub fn plan(&self) -> &UpdatePlan {
        &self.plan
    }
    /// Number of skeletons, not packs, vectorized in the most recent step.
    pub fn wide_counts(&self) -> (usize, usize) {
        (self.wide_world, self.wide_mesh)
    }
    pub fn step(&mut self, instances: &mut [Instance], delta: f32) -> Result<(), Error> {
        for item in instances.iter_mut() {
            item.advance(delta)?;
        }
        self.solve(instances);
        Ok(())
    }
    /// After custom track/event application and Skeleton::update, evaluate
    /// world matrices and write one independent indexed mesh per instance.
    pub fn solve(&mut self, instances: &mut [Instance]) {
        self.wide_world = 0;
        self.wide_mesh = 0;
        let (chunks, tail) = instances.as_chunks_mut::<4>();
        for pack in chunks {
            let wide = pack.iter().all(|a| self.plan.supports_wide(&a.skeleton))
                && pack[1..].iter().all(|a| {
                    a.skeleton
                        .bones()
                        .iter()
                        .zip(pack[0].skeleton.bones())
                        .all(|(l, r)| l.inherit() == r.inherit() && l.is_active() == r.is_active())
                });
            if wide {
                // Skin-gated bones are absent from the plan. Preserve each lane's
                // previous transform rather than inheriting another pack's world.
                for (i, bone) in pack[0].skeleton.bones().iter().enumerate() {
                    if !bone.is_active() {
                        self.world[i] = Matrix::gather(pack.each_ref().map(|a| &a.skeleton), i);
                    }
                }
                world::run(
                    self.plan.operations(),
                    pack.each_mut().map(|a| &mut a.skeleton),
                    &mut self.world,
                );
                self.wide_world += 4;
            } else {
                for a in &mut *pack {
                    a.skeleton.update_world_transform(Physics::Update);
                }
            }
            if pack[0].skeleton.data().id() == self.plan.data
                && pack[1..]
                    .iter()
                    .all(|a| same_geometry(&pack[0].skeleton, &a.skeleton))
            {
                let [a, b, c, d] = pack;
                let poses = [&a.skeleton, &b.skeleton, &c.skeleton, &d.skeleton];
                if !wide {
                    for (i, m) in self.world.iter_mut().enumerate() {
                        *m = Matrix::gather(poses, i);
                    }
                }
                self.group.render(
                    poses,
                    [&mut a.mesh, &mut b.mesh, &mut c.mesh, &mut d.mesh],
                    &self.world,
                );
                self.wide_mesh += 4;
            } else {
                for a in pack {
                    self.scalar.render(&a.skeleton, &mut a.mesh);
                }
            }
        }
        for a in tail {
            a.skeleton.update_world_transform(Physics::Update);
            self.scalar.render(&a.skeleton, &mut a.mesh);
        }
    }
}
fn same_geometry(a: &Skeleton, b: &Skeleton) -> bool {
    a.data().id() == b.data().id()
        && a.draw_order() == b.draw_order()
        && a.slots().iter().zip(b.slots()).all(|(a, b)| {
            a.applied_sequence_index() == b.applied_sequence_index()
                && match (a.applied_attachment(), b.applied_attachment()) {
                    (Some(l), Some(r)) => std::ptr::eq(l, r),
                    (None, None) => true,
                    _ => false,
                }
        })
}
