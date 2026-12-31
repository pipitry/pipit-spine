use crate::{
    Atlas, AttachmentData, BlendMode, Skeleton, SkeletonClipper, Slot,
    geometry::{Binding, Matrix, skin},
};
use std::sync::Arc;

/// Float colors are straight, as in spine-cpp before RGBA8 conversion.
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct Vertex {
    pub pos: [f32; 2],
    pub uv: [f32; 2],
    pub color: [f32; 4],
    pub dark_color: [f32; 4],
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Batch {
    /// None means this region is absent in the atlas; never redirect to page 0.
    pub page: Option<usize>,
    pub blend: BlendMode,
    pub first_index: usize,
    pub index_count: usize,
}
#[derive(Default, Debug, Clone, PartialEq)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub batches: Vec<Batch>,
}
impl Mesh {
    pub fn clear(&mut self) {
        self.vertices.clear();
        self.indices.clear();
        self.batches.clear();
    }
    fn append(&mut self, part: Part<'_>, tint: Tint, page: Option<usize>, blend: BlendMode) {
        if part.indices.is_empty() || part.xy.len() != part.uv.len() {
            return;
        }
        let base = self.vertices.len() as u32;
        let first_index = self.indices.len();
        self.vertices.extend(
            part.xy
                .as_chunks::<2>()
                .0
                .iter()
                .zip(part.uv.as_chunks::<2>().0)
                .map(|(p, t)| Vertex {
                    pos: [p[0], p[1]],
                    uv: [t[0], t[1]],
                    color: tint.light,
                    dark_color: tint.dark,
                }),
        );
        self.indices.extend(part.indices.iter().map(|i| base + i));
        if let Some(last) = self.batches.last_mut()
            && page.is_some()
            && last.page == page
            && last.blend == blend
        {
            last.index_count += part.indices.len();
        } else {
            self.batches.push(Batch {
                page,
                blend,
                first_index,
                index_count: part.indices.len(),
            });
        }
    }
}
pub(crate) struct Tint {
    pub(crate) light: [f32; 4],
    pub(crate) dark: [f32; 4],
}
impl Tint {
    pub(crate) fn new(s: &Skeleton, slot: &Slot, attachment: [f32; 4]) -> Self {
        let light = std::array::from_fn(|i| s.color()[i] * slot.applied_color()[i] * attachment[i]);
        let [r, g, b] = if slot.applied_has_dark_color() {
            slot.applied_dark_color()
        } else {
            [0.; 3]
        };
        Self {
            light,
            dark: [r, g, b, 1.],
        }
    }
}
pub(crate) struct Part<'a> {
    pub(crate) xy: &'a [f32],
    pub(crate) uv: &'a [f32],
    pub(crate) indices: &'a [u32],
}
#[derive(Default)]
pub(crate) struct Masks {
    pool: Vec<SkeletonClipper>,
    pub(crate) active: Vec<(usize, Option<usize>)>,
}
impl Masks {
    pub(crate) fn end(&mut self, index: usize) {
        self.active.retain(|&(i, end)| {
            if end == Some(index) {
                self.pool[i].clip_end();
                false
            } else {
                true
            }
        });
    }
    pub(crate) fn start(&mut self, xy: &[f32], clip: &crate::ClippingAttachment) {
        let i = self
            .pool
            .iter()
            .position(|c| !c.is_clipping())
            .unwrap_or(self.pool.len());
        if i == self.pool.len() {
            self.pool.push(SkeletonClipper::new());
        }
        if self.pool[i].clip_start(xy, clip.convex(), clip.inverse()) {
            self.active.push((i, clip.end_slot_index()));
        }
    }
    pub(crate) fn apply<'a>(&'a mut self, mut part: Part<'a>) -> Part<'a> {
        // Intersection commutes. Iterating the pool lets one clipper borrow
        // the previous clipper's output directly, even for crossing lifetimes.
        for mask in &mut self.pool {
            if mask.is_clipping() {
                mask.clip_triangles(part.xy, part.indices, part.uv, 2);
                part = Part {
                    xy: mask.clipped_vertices(),
                    uv: mask.clipped_uvs(),
                    indices: mask.clipped_triangles(),
                };
                if part.indices.is_empty() {
                    break;
                }
            }
        }
        part
    }
    pub(crate) fn clear(&mut self) {
        for (i, _) in self.active.drain(..) {
            self.pool[i].clip_end();
        }
    }
}

pub struct SkeletonRenderer {
    group: Group<1>,
    world: Vec<Matrix<1>>,
}
impl SkeletonRenderer {
    pub fn new(atlas: Arc<Atlas>) -> Self {
        Self {
            group: Group::new(atlas),
            world: Vec::new(),
        }
    }
    pub fn render(&mut self, s: &Skeleton, out: &mut Mesh) {
        self.world.clear();
        self.world
            .extend((0..s.bones().len()).map(|i| Matrix::gather([s], i)));
        self.group.render([s], [out], &self.world);
    }
}

pub(crate) struct Group<const N: usize> {
    atlas: Arc<Atlas>,
    bindings: Vec<Binding>,
    path: String,
    masks: [Masks; N],
    xy: [Vec<f32>; N],
}
impl<const N: usize> Group<N> {
    pub fn new(atlas: Arc<Atlas>) -> Self {
        Self {
            atlas,
            bindings: Vec::new(),
            path: String::new(),
            masks: std::array::from_fn(|_| Masks::default()),
            xy: std::array::from_fn(|_| Vec::new()),
        }
    }
    pub fn render(
        &mut self,
        poses: [&Skeleton; N],
        mut meshes: [&mut Mesh; N],
        world: &[Matrix<N>],
    ) {
        for m in &mut meshes {
            m.clear();
        }
        self.bindings
            .resize_with(poses[0].slots().len(), Binding::default);
        for &id in poses[0].draw_order() {
            if id >= poses[0].slots().len() {
                continue;
            }
            let slots = poses.map(|s| &s.slots()[id]);
            if let Some(attachment) = slots[0].applied_attachment() {
                let bone = slots[0].bone_index();
                let binding = &mut self.bindings[id];
                for xy in &mut self.xy {
                    xy.clear();
                }
                let (color, indices) = match attachment {
                    AttachmentData::Region(a) => {
                        binding.resolve(slots[0], &self.atlas, &mut self.path);
                        binding.quad(world[bone], &mut self.xy);
                        (a.color(), &[0, 1, 2, 2, 3, 0][..])
                    }
                    AttachmentData::Mesh(a) => {
                        binding.resolve(slots[0], &self.atlas, &mut self.path);
                        skin(world, slots, a.vertices(), &mut self.xy);
                        (a.color(), a.triangles())
                    }
                    AttachmentData::Clipping(a) => {
                        skin(world, slots, a.vertices(), &mut self.xy);
                        for (i, mask) in self.masks.iter_mut().enumerate() {
                            mask.end(id);
                            if poses[i].bones()[bone].is_active() {
                                mask.start(&self.xy[i], a);
                            }
                        }
                        continue;
                    }
                    _ => ([0.; 4], &[][..]),
                };
                let blend = poses[0].data().slots()[id].blend_mode();
                for i in 0..N {
                    if color[3] <= 0.
                        || slots[i].applied_color()[3] <= 0.
                        || !poses[i].bones()[bone].is_active()
                    {
                        continue;
                    }
                    let tint = Tint::new(poses[i], slots[i], color);
                    let part = self.masks[i].apply(Part {
                        xy: &self.xy[i],
                        uv: &binding.uv,
                        indices,
                    });
                    meshes[i].append(part, tint, binding.page, blend);
                }
            }
            for mask in &mut self.masks {
                mask.end(id);
            }
        }
        for mask in &mut self.masks {
            mask.clear();
        }
    }
}
