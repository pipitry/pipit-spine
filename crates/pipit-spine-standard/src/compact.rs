//! Shared immutable topology and two destinations for the same skinning loop.
use crate::{
    Atlas, AttachmentData as A, Batch, BlendMode, Error, Skeleton,
    geometry::{Binding, points},
    render::{Masks, Part, Tint},
    world::Wide,
};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct CompactVertex {
    pub pos: [f32; 2],
    pub uv: [f32; 2],
    pub light: u32,
    pub dark: u32,
}
const _: () = assert!(size_of::<CompactVertex>() == 24);
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompactMesh {
    pub vertices: Vec<CompactVertex>,
    pub indices: Vec<u16>,
    pub batches: Vec<Batch>,
}
pub(crate) fn pack(c: [f32; 4]) -> u32 {
    u32::from_le_bytes(c.map(|v| (v * 255.) as u8))
}
pub(crate) fn invalid(message: &str) -> Error {
    Error::InvalidValue {
        message: message.into(),
    }
}
impl CompactMesh {
    pub fn clear(&mut self) {
        self.vertices.clear();
        self.indices.clear();
        self.batches.clear();
    }
    pub(crate) fn batch(&mut self, page: Option<usize>, blend: BlendMode, count: usize) {
        if let Some(b) = self.batches.last_mut()
            && page.is_some()
            && page == b.page
            && b.blend == blend
        {
            b.index_count += count;
        } else {
            self.batches.push(Batch {
                page,
                blend,
                first_index: self.indices.len(),
                index_count: count,
            });
        }
    }
    pub(crate) fn check(&self, n: usize) -> Result<u16, Error> {
        if self.vertices.len() + n > 65536 || self.vertices.len() > 65535 {
            return Err(invalid("compact mesh exceeds u16; use Mesh"));
        }
        Ok(self.vertices.len() as u16)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    Compact,
    Dynamic,
}
#[derive(Debug, Default)]
pub struct StaticSlot {
    pub page: Option<usize>,
    pub blend: Option<BlendMode>,
    pub uv: Vec<[f32; 2]>,
    pub indices: Vec<u16>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DynamicSlot {
    Static {
        slot: usize,
        first: usize,
        light: u32,
        dark: u32,
    },
    Clipped {
        first: usize,
        count: usize,
        page: Option<usize>,
        blend: BlendMode,
    },
}
/// Slots are in draw order. Invisible attachments have no entry. Clipped
/// indices are relative to the clipped vertex buffer, not to the slot.
#[derive(Default, Debug)]
pub struct DynamicFrame {
    pub positions: Vec<[f32; 2]>,
    pub slots: Vec<DynamicSlot>,
    pub clipped: CompactMesh,
}
impl DynamicFrame {
    pub fn expand(&self, table: &[StaticSlot], out: &mut CompactMesh) -> Result<(), Error> {
        out.clear();
        let mut cursor = 0;
        for &draw in &self.slots {
            match draw {
                DynamicSlot::Static {
                    slot,
                    first,
                    light,
                    dark,
                } => {
                    let part = table
                        .get(slot)
                        .ok_or_else(|| invalid("missing static slot"))?;
                    let blend = part.blend.ok_or_else(|| invalid("missing blend"))?;
                    let base = out.check(part.uv.len())?;
                    let pos = self
                        .positions
                        .get(first..)
                        .and_then(|v| v.get(..part.uv.len()))
                        .ok_or_else(|| invalid("missing positions"))?;
                    out.vertices
                        .extend(pos.iter().zip(&part.uv).map(|(&pos, &uv)| CompactVertex {
                            pos,
                            uv,
                            light,
                            dark,
                        }));
                    out.batch(part.page, blend, part.indices.len());
                    out.indices.extend(part.indices.iter().map(|v| v + base));
                }
                DynamicSlot::Clipped {
                    first,
                    count,
                    page,
                    blend,
                } => {
                    let indices = &self.clipped.indices[first..first + count];
                    let end = indices
                        .iter()
                        .copied()
                        .max()
                        .map_or(cursor, |v| usize::from(v) + 1);
                    let base = out.check(end - cursor)?;
                    out.vertices
                        .extend_from_slice(&self.clipped.vertices[cursor..end]);
                    out.batch(page, blend, count);
                    out.indices
                        .extend(indices.iter().map(|i| base + (*i - cursor as u16)));
                    cursor = end;
                }
            }
        }
        Ok(())
    }
}
#[derive(Default)]
pub(crate) struct Frame {
    pub mesh: CompactMesh,
    pub dynamic: DynamicFrame,
}
impl Frame {
    pub fn clear(&mut self) {
        self.mesh.clear();
        self.dynamic.slots.clear();
        self.dynamic.positions.clear();
        self.dynamic.clipped.clear();
    }
}
struct Draw {
    slot: usize,
    binding: Binding,
    color: [u32; 2],
    indices: Vec<u32>,
}
pub(crate) struct Layout {
    pub table: Vec<StaticSlot>,
    draws: Vec<Draw>,
}
impl Layout {
    pub fn new(s: &Skeleton, atlas: &Arc<Atlas>) -> Result<Self, Error> {
        let mut table: Vec<_> = s.slots().iter().map(|_| StaticSlot::default()).collect();
        let mut draws = Vec::new();
        let mut temp = String::new();
        for &id in s.draw_order() {
            let slot = &s.slots()[id];
            let mut binding = Binding::default();
            let mut color = [0; 2];
            let mut indices = Vec::new();
            if let Some(a) = slot.applied_attachment()
                && s.bones()[slot.bone_index()].is_active()
            {
                let (t, tri) = match a {
                    A::Region(r) => (r.color(), &[0, 1, 2, 2, 3, 0][..]),
                    A::Mesh(m) => (m.color(), m.triangles()),
                    _ => ([0.; 4], &[][..]),
                };
                if t[3] > 0. && slot.applied_color()[3] > 0. && !tri.is_empty() {
                    binding.resolve(slot, atlas, &mut temp);
                    let tint = Tint::new(s, slot, t);
                    color = [pack(tint.light), pack(tint.dark)];
                    let uv = binding.uv.as_chunks::<2>().0;
                    if uv.len() > 65536 || tri.iter().any(|&i| i as usize >= uv.len()) {
                        return Err(invalid("invalid compact topology"));
                    }
                    indices.extend_from_slice(tri);
                    table[id] = StaticSlot {
                        page: binding.page,
                        blend: Some(s.data().slots()[id].blend_mode()),
                        uv: uv.to_vec(),
                        indices: tri.iter().map(|i| *i as u16).collect(),
                    };
                }
            }
            draws.push(Draw {
                slot: id,
                binding,
                color,
                indices,
            });
        }
        Ok(Self { table, draws })
    }
}
#[derive(Default)]
pub(crate) struct Scratch {
    masks: [Masks; 4],
    xy: [Vec<f32>; 4],
}
impl Scratch {
    pub fn draw(
        &mut self,
        s: &Skeleton,
        layout: &Layout,
        bones: &[Wide],
        frames: &mut [Frame; 4],
        output: Output,
    ) -> Result<(), Error> {
        for m in &mut self.masks {
            m.clear();
        }
        for f in &mut *frames {
            f.clear();
        }
        for draw in &layout.draws {
            let id = draw.slot;
            let slot = &s.slots()[id];
            let bone = slot.bone_index();
            let part = &layout.table[id];
            if let Some(A::Clipping(c)) = slot.applied_attachment() {
                for m in &mut self.masks {
                    m.end(id);
                }
                if s.bones()[bone].is_active() {
                    for xy in &mut self.xy {
                        xy.clear();
                    }
                    points(bones, [slot; 4], c.vertices(), |[x, y]| {
                        for (i, v) in self.xy.iter_mut().enumerate() {
                            v.extend_from_slice(&[x[i], y[i]]);
                        }
                    });
                    for (m, v) in self.masks.iter_mut().zip(&self.xy) {
                        m.start(v, c);
                    }
                }
                continue;
            }
            if let Some(blend) = part.blend {
                let [light, dark] = draw.color;
                let clip = self.masks.iter().any(|m| !m.active.is_empty());
                if clip {
                    for xy in &mut self.xy {
                        xy.clear();
                    }
                } else {
                    for f in &mut *frames {
                        match output {
                            Output::Compact => {
                                let m = &mut f.mesh;
                                let base = m.check(part.uv.len())?;
                                m.batch(part.page, blend, part.indices.len());
                                m.indices.extend(part.indices.iter().map(|i| base + i));
                            }
                            Output::Dynamic => {
                                let d = &mut f.dynamic;
                                d.slots.push(DynamicSlot::Static {
                                    slot: id,
                                    first: d.positions.len(),
                                    light,
                                    dark,
                                });
                            }
                        }
                    }
                }
                let mut j = 0;
                let mut emit = |[x, y]: [[f32; 4]; 2]| {
                    for i in 0..4 {
                        let pos = [x[i], y[i]];
                        if clip {
                            self.xy[i].extend_from_slice(&pos);
                        } else if output == Output::Dynamic {
                            frames[i].dynamic.positions.push(pos);
                        } else {
                            frames[i].mesh.vertices.push(CompactVertex {
                                pos,
                                uv: part.uv[j],
                                light,
                                dark,
                            });
                        }
                    }
                    j += 1;
                };
                match slot.applied_attachment() {
                    Some(A::Mesh(m)) => points(bones, [slot; 4], m.vertices(), &mut emit),
                    Some(A::Region(_)) => {
                        for [x, y] in draw.binding.corners {
                            emit(bones[bone].point([x; 4], [y; 4]));
                        }
                    }
                    _ => {}
                }
                if j != part.uv.len() {
                    return Err(invalid("malformed UV count"));
                }
                if clip {
                    self.clipped(draw, frames, output, blend)?;
                }
            }
            for m in &mut self.masks {
                m.end(id);
            }
        }
        Ok(())
    }
    fn clipped(
        &mut self,
        draw: &Draw,
        frames: &mut [Frame; 4],
        output: Output,
        blend: BlendMode,
    ) -> Result<(), Error> {
        let [light, dark] = draw.color;
        for (i, f) in frames.iter_mut().enumerate() {
            let p = self.masks[i].apply(Part {
                xy: &self.xy[i],
                uv: &draw.binding.uv,
                indices: &draw.indices,
            });
            if p.indices.is_empty() {
                continue;
            }
            let m = if output == Output::Dynamic {
                let d = &mut f.dynamic;
                d.slots.push(DynamicSlot::Clipped {
                    first: d.clipped.indices.len(),
                    count: p.indices.len(),
                    page: draw.binding.page,
                    blend,
                });
                &mut d.clipped
            } else {
                &mut f.mesh
            };
            let base = m.check(p.xy.len() / 2)?;
            m.batch(draw.binding.page, blend, p.indices.len());
            m.indices.extend(p.indices.iter().map(|i| base + *i as u16));
            m.vertices.extend(
                p.xy.as_chunks::<2>()
                    .0
                    .iter()
                    .zip(p.uv.as_chunks::<2>().0)
                    .map(|(&pos, &uv)| CompactVertex {
                        pos,
                        uv,
                        light,
                        dark,
                    }),
            );
        }
        Ok(())
    }
}
