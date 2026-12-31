//! Bridge for unsupported constraints. The core's individual solvers are
//! private. Run its dependency prefix once, then resume FK in SoA after the
//! last constraint. No replay of a stateful solver or scalar FK of the tail.
use crate::{
    CompiledLoop, Inherit, Physics, Skeleton, Timeline, UpdateCacheItem as Op, simd::Local,
    world::Wide,
};
use std::array::from_fn;

pub(crate) struct Split {
    pub tail: Vec<usize>,
    pub prefix: Vec<usize>,
}
impl Split {
    pub fn compile(s: &Skeleton) -> Option<Self> {
        let ops = s.update_cache_items();
        let cut = ops
            .iter()
            .rposition(|op| !matches!(op, Op::Bone(_)))
            .map_or(0, |i| i + 1);
        let mut protected = vec![false; s.bones().len()];
        for op in &ops[..cut] {
            match *op {
                Op::Bone(b) => protected[b] = true,
                Op::Slider(i) => {
                    let d = s.slider_constraints()[i].data(s);
                    let anim = d.animation(s.data())?;
                    if let Some(j) = d.bone_index() {
                        protected[j] = true;
                    }
                    for t in anim.timelines() {
                        let Timeline::Bone(t) = t else { return None };
                        protected[t.bone_index()] = true;
                    }
                }
                Op::Ik(i) => {
                    for &j in s.ik_constraints()[i].bones() {
                        protected[j] = true;
                    }
                }
                Op::Transform(i) => {
                    let d = s.transform_constraints()[i].data(s);
                    protected[d.source_index()] = true;
                    for &j in d.bones() {
                        protected[j] = true;
                    }
                }
                Op::Path(i) => {
                    for &j in s.path_constraints()[i].bones() {
                        protected[j] = true;
                    }
                }
                Op::Physics(i) => protected[s.physics_constraints()[i].data(s).bone_index()] = true,
            }
        }
        for (i, b) in s.bones().iter().enumerate() {
            protected[i] |= !b.is_active() || b.inherit() == Inherit::NoRotationOrReflection;
        }
        // Every ancestor of a scalar dependency has to stay active too.
        for j in (0..protected.len()).rev() {
            if protected[j]
                && let Some(p) = s.bones()[j].parent_index()
            {
                protected[p] = true;
            }
        }
        let tail: Vec<_> = ops[cut..]
            .iter()
            .filter_map(|op| match *op {
                Op::Bone(i) if !protected[i] => Some(i),
                _ => None,
            })
            .collect();
        if tail.is_empty() {
            return None;
        }
        let prefix = (0..protected.len()).filter(|i| protected[*i]).collect();
        Some(Self { prefix, tail })
    }
}

pub(crate) struct Bridge {
    lanes: [Skeleton; 4],
}
impl Bridge {
    pub fn new(plan: &CompiledLoop, split: &Split) -> Self {
        let mut s = plan.template.clone();
        for &i in &split.tail {
            s.bones_mut()[i].set_active(false);
        }
        Self {
            lanes: from_fn(|_| s.clone()),
        }
    }
    pub fn solve(
        &mut self,
        split: &Split,
        plan: &CompiledLoop,
        local: &[Local],
        world: &mut [Wide],
        dt: f32,
    ) {
        for (k, s) in self.lanes.iter_mut().enumerate() {
            for &i in &split.prefix {
                let l = local[i];
                let b = &mut s.bones_mut()[i];
                l.scatter(b, k);
            }
            s.update(dt);
            s.update_world_transform(if plan.physics {
                Physics::Update
            } else {
                Physics::None
            });
        }
        for &i in &split.prefix {
            world[i] = Wide::gather(self.lanes.each_ref(), i);
        }
        let s = &plan.template;
        for &i in &split.tail {
            let b = &s.bones()[i];
            world[i] = crate::simd::fk(
                local[i],
                b.parent_index().map(|p| world[p]),
                b.inherit(),
                s.scale_y(),
            );
        }
    }
}
