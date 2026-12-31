//! Positions are produced in groups of N skeletons. A vertex weight is fetched
//! once, then multiplied across the group before moving to the next influence.
use crate::{Atlas, AtlasRegion, AttachmentData, MeshVertices, RegionAttachment, Skeleton, Slot};
use std::sync::Arc;

pub(crate) type Lane<const N: usize> = [f32; N];
#[derive(Clone, Copy)]
pub(crate) struct Matrix<const N: usize> {
    pub a: Lane<N>,
    pub b: Lane<N>,
    pub c: Lane<N>,
    pub d: Lane<N>,
    pub x: Lane<N>,
    pub y: Lane<N>,
}
impl<const N: usize> Matrix<N> {
    pub fn scatter(&self, b: &mut crate::Bone, i: usize) {
        b.set_a(self.a[i]);
        b.set_b(self.b[i]);
        b.set_c(self.c[i]);
        b.set_d(self.d[i]);
        b.set_world_x(self.x[i]);
        b.set_world_y(self.y[i]);
    }
    pub fn gather(poses: [&Skeleton; N], index: usize) -> Self {
        let bones = poses.map(|s| &s.bones()[index]);
        Self {
            a: bones.map(|b| b.a()),
            b: bones.map(|b| b.b()),
            c: bones.map(|b| b.c()),
            d: bones.map(|b| b.d()),
            x: bones.map(|b| b.world_x()),
            y: bones.map(|b| b.world_y()),
        }
    }
    #[inline]
    pub(crate) fn point(self, x: Lane<N>, y: Lane<N>) -> [Lane<N>; 2] {
        [
            std::array::from_fn(|i| self.a[i] * x[i] + self.b[i] * y[i] + self.x[i]),
            std::array::from_fn(|i| self.c[i] * x[i] + self.d[i] * y[i] + self.y[i]),
        ]
    }
}

pub(crate) fn skin<const N: usize>(
    bones: &[Matrix<N>],
    slots: [&Slot; N],
    vertices: &MeshVertices,
    out: &mut [Vec<f32>; N],
) {
    points(bones, slots, vertices, |[x, y]| {
        for i in 0..N {
            out[i].extend_from_slice(&[x[i], y[i]]);
        }
    });
}
pub(crate) fn points<const N: usize>(
    bones: &[Matrix<N>],
    slots: [&Slot; N],
    vertices: &MeshVertices,
    mut emit: impl FnMut([Lane<N>; 2]),
) {
    let offsets = slots.map(|s| s.applied_deform());
    match vertices {
        MeshVertices::Unweighted(points) => {
            let m = bones[slots[0].bone_index()];
            for (j, &[x, y]) in points.iter().enumerate() {
                let channel = |k, v| {
                    offsets.map(|d| {
                        if d.len() >= points.len() * 2 {
                            d[j * 2 + k]
                        } else {
                            v
                        }
                    })
                };
                emit(m.point(channel(0, x), channel(1, y)));
            }
        }
        MeshVertices::Weighted(points) => {
            let mut cursor = 0;
            for weights in points {
                let mut sum = [[0.; N]; 2];
                for w in weights {
                    let Some(m) = bones.get(w.bone) else {
                        cursor += 2;
                        continue;
                    };
                    let x = offsets.map(|d| w.x + d.get(cursor).copied().unwrap_or_default());
                    let y = offsets.map(|d| w.y + d.get(cursor + 1).copied().unwrap_or_default());
                    let [px, py] = m.point(x, y);
                    for i in 0..N {
                        sum[0][i] += px[i] * w.weight;
                        sum[1][i] += py[i] * w.weight;
                    }
                    cursor += 2;
                }
                emit(sum);
            }
        }
    }
}

/// One immutable atlas per renderer. Keep the source Arc alive: pointer reuse
/// after a skin change must never make stale geometry look like a cache hit.
#[derive(Default)]
pub(crate) struct Binding {
    source: Option<Arc<AttachmentData>>,
    sequence: i32,
    pub page: Option<usize>,
    pub corners: [[f32; 2]; 4],
    pub uv: Vec<f32>,
}
impl Binding {
    pub fn resolve(&mut self, slot: &Slot, atlas: &Atlas, temp: &mut String) {
        let Some(attachment) = slot.applied().attachment_arc() else {
            return;
        };
        let sequence = slot.applied_sequence_index();
        if self.sequence == sequence
            && self
                .source
                .as_ref()
                .is_some_and(|a| Arc::ptr_eq(a, attachment))
        {
            return;
        }
        self.source = Some(attachment.clone());
        self.sequence = sequence;
        self.uv.clear();
        let path = match attachment.as_ref() {
            AttachmentData::Region(r) => r.sequence().resolve_path(r.path(), sequence, temp),
            AttachmentData::Mesh(m) => m.sequence().resolve_path(m.path(), sequence, temp),
            _ => return,
        };
        let region = atlas.find_region(path);
        self.page = region.map(AtlasRegion::page);
        match attachment.as_ref() {
            AttachmentData::Region(r) => {
                self.corners = corners(r, region);
                let [u, v, s, t] =
                    region.map_or([0., 0., 1., 1.], |r| [r.u(), r.v(), r.u2(), r.v2()]);
                let mut uv = [[s, t], [u, t], [u, v], [s, v]];
                if let Some(r) = region {
                    uv.rotate_right((r.degrees().rem_euclid(360) / 90) as usize);
                }
                self.uv.extend_from_slice(uv.as_flattened());
            }
            AttachmentData::Mesh(m) => {
                for &uv in m.region_uvs() {
                    self.uv
                        .extend_from_slice(&region.map_or(uv, |r| map_uv(atlas, r, uv)));
                }
            }
            _ => {}
        }
    }
    pub fn quad<const N: usize>(&self, m: Matrix<N>, out: &mut [Vec<f32>; N]) {
        for [x, y] in self.corners {
            let [px, py] = m.point([x; N], [y; N]);
            for i in 0..N {
                out[i].extend_from_slice(&[px[i], py[i]]);
            }
        }
    }
}

fn corners(a: &RegionAttachment, r: Option<&AtlasRegion>) -> [[f32; 2]; 4] {
    let w = a.width() * a.scale_x();
    let h = a.height() * a.scale_y();
    let (left, bottom, right, top) = if let Some(r) = r {
        let sx = a.width() / r.original_width().max(1) as f32 * a.scale_x();
        let sy = a.height() / r.original_height().max(1) as f32 * a.scale_y();
        let x = -0.5 * w + r.offset_x() * sx;
        let y = -0.5 * h + r.offset_y() * sy;
        let mut size = r.packed_size();
        if r.degrees().rem_euclid(180) == 90 {
            size.swap(0, 1);
        }
        (x, y, x + size[0] as f32 * sx, y + size[1] as f32 * sy)
    } else {
        (-w * 0.5, -h * 0.5, w * 0.5, h * 0.5)
    };
    let (sin, cos) = f64::from(a.rotation().to_radians()).sin_cos();
    [[right, bottom], [left, bottom], [left, top], [right, top]].map(|[x, y]| {
        [
            x * cos as f32 + a.x() - y * sin as f32,
            y * cos as f32 + a.y() + x * sin as f32,
        ]
    })
}

fn map_uv(atlas: &Atlas, r: &AtlasRegion, [u, v]: [f32; 2]) -> [f32; 2] {
    let page = &atlas.pages()[r.page()];
    let [ox, oy] = r.offset();
    let w = r.original_width().max(1) as f32;
    let h = r.original_height().max(1) as f32;
    let right = w - ox;
    let top = h - oy;
    let pw = r.packed_width() as f32;
    let ph = r.packed_height() as f32;
    let [x, y] = match r.degrees() {
        90 => [v * h - (top - pw), (1. - u) * w - (right - ph)],
        180 => [(1. - u) * w - (right - pw), (1. - v) * h - oy],
        270 => [(1. - v) * h - oy, u * w - ox],
        _ => [u * w - ox, v * h - (top - ph)],
    };
    let v = (r.y() as f32 + y) / page.height.max(1) as f32;
    [
        (r.x() as f32 + x) / page.width.max(1) as f32,
        if atlas.is_v_flipped() { 1. - v } else { v },
    ]
}
