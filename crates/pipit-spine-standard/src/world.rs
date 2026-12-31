//! Compiled four-lane subset of the changeable Spine update cache. An unsupported
//! operation falls back *before* any pose is written (physics must run once).
use crate::{
    Inherit, Skeleton, TransformProperty as Property, UpdateCacheItem as Op,
    geometry::{Lane, Matrix},
};

pub(crate) type Wide = Matrix<4>;
type Row = Lane<4>;

pub(crate) fn supported(s: &Skeleton) -> bool {
    s.update_cache_items().iter().all(|op| match *op {
        Op::Bone(i) => {
            s.bones()[i].is_active() && s.bones()[i].inherit() != Inherit::NoRotationOrReflection
        }
        Op::Transform(i) => {
            let c = &s.transform_constraints()[i];
            let d = c.data(s);
            c.is_active()
                && !d.local_source()
                && !d.local_target()
                && !d.clamp()
                && d.properties().iter().all(|p| {
                    matches!(p.property, Property::X | Property::Y)
                        && p.to
                            .iter()
                            .all(|t| matches!(t.property, Property::X | Property::Y))
                })
                && c.source(s).data_index() == d.source_index()
                && c.bones() == d.bones()
                && c.bones()
                    .iter()
                    .all(|&j| s.bones().get(j).is_some_and(|b| b.is_active()))
        }
        _ => false,
    }) && s
        .bones()
        .iter()
        .all(|b| !b.is_active() || b.parent(s).is_none_or(|p| p.is_active()))
}

/// Keep FP contraction identical to the scalar FK solver. No horizontal reductions.
#[inline(never)]
pub(crate) fn compose(p: Wide, local: Wide) -> Wide {
    let dot = |a: Row, b: Row, x: Row, y: Row| -> Row {
        std::array::from_fn(|i| a[i].mul_add(x[i], b[i] * y[i]))
    };
    let mut x = dot(p.a, p.b, local.x, local.y);
    let mut y = dot(p.c, p.d, local.x, local.y);
    for i in 0..4 {
        x[i] += p.x[i];
        y[i] += p.y[i];
    }
    Wide {
        a: dot(p.a, p.b, local.a, local.c),
        b: dot(p.a, p.b, local.b, local.d),
        c: dot(p.c, p.d, local.a, local.c),
        d: dot(p.c, p.d, local.b, local.d),
        x,
        y,
    }
}

// Normalize only the parent basis. Child origins always inherit the full
// affine transform. Reflection depends on both the determinant and Y-down.
fn unscaled(p: Wide, local: &mut Wide, poses: [&Skeleton; 4], index: usize) {
    for (i, s) in poses.into_iter().enumerate() {
        let b = s.bones()[index].pose();
        let (sx, sy) = (s.scale_x(), s.scale_y());
        let (sin, cos) = f64::from(b.rotation.to_radians()).sin_cos();
        let (sin, cos) = (sin as f32, cos as f32);
        let x = (p.a[i] * cos + p.b[i] * sin) / sx;
        let y = (p.c[i] * cos + p.d[i] * sin) / sy;
        let norm = x * x + y * y;
        let (x, y) = if norm.is_finite() && norm > 1e-24 && sx != 0. && sy != 0. {
            let inv = 1. / (f64::from(norm).sqrt() as f32);
            (x * inv, y * inv)
        } else {
            (cos, sin)
        };
        let reflected = (p.a[i] * p.d[i] - p.b[i] * p.c[i] < 0.) != ((sx < 0.) != (sy < 0.));
        let (u, v) = if b.inherit == Inherit::NoScale && reflected {
            (y, -x)
        } else {
            (-y, x)
        };
        let (sin_x, cos_x) = f64::from(b.shear_x.to_radians()).sin_cos();
        let (sin_y, cos_y) = f64::from((90. + b.shear_y).to_radians()).sin_cos();
        let (a, c) = (cos_x as f32 * b.scale_x, sin_x as f32 * b.scale_x);
        let (bb, d) = (cos_y as f32 * b.scale_y, sin_y as f32 * b.scale_y);
        local.a[i] = x.mul_add(a, u * c) * sx;
        local.b[i] = x.mul_add(bb, u * d) * sx;
        local.c[i] = y.mul_add(a, v * c) * sy;
        local.d[i] = y.mul_add(bb, v * d) * sy;
    }
}

fn fk(poses: [&Skeleton; 4], index: usize, world: &[Wide]) -> Wide {
    let locals = poses.map(|s| s.bones()[index].pose());
    let bases = locals.map(|p| {
        let (sin_x, cos_x) = f64::from((p.rotation + p.shear_x).to_radians()).sin_cos();
        let (sin_y, cos_y) = f64::from((p.rotation + 90. + p.shear_y).to_radians()).sin_cos();
        [
            cos_x as f32 * p.scale_x,
            cos_y as f32 * p.scale_y,
            sin_x as f32 * p.scale_x,
            sin_y as f32 * p.scale_y,
        ]
    });
    let mut local = Wide {
        a: bases.map(|b| b[0]),
        b: bases.map(|b| b[1]),
        c: bases.map(|b| b[2]),
        d: bases.map(|b| b[3]),
        x: locals.map(|p| p.x),
        y: locals.map(|p| p.y),
    };
    if let Some(parent) = poses[0].bones()[index].parent_index() {
        let p = world[parent];
        if locals[0].inherit == Inherit::Normal {
            return compose(p, local);
        }
        for (i, pose) in locals.iter().enumerate() {
            local.x[i] = p.a[i].mul_add(pose.x, p.b[i] * pose.y) + p.x[i];
            local.y[i] = p.c[i].mul_add(pose.x, p.d[i] * pose.y) + p.y[i];
        }
        if locals[0].inherit != Inherit::OnlyTranslation {
            unscaled(p, &mut local, poses, index);
            return local;
        }
    } else {
        for (i, s) in poses.iter().enumerate() {
            local.x[i] = local.x[i] * s.scale_x() + s.x();
            local.y[i] = local.y[i] * s.scale_y() + s.y();
        }
    }
    // Both roots and translation-only children use the skeleton's basis.
    for (i, s) in poses.iter().enumerate() {
        local.a[i] *= s.scale_x();
        local.b[i] *= s.scale_x();
        local.c[i] *= s.scale_y();
        local.d[i] *= s.scale_y();
    }
    local
}

#[inline(never)]
fn translate(dst: &mut Row, value: Row, scale: Row, mix: Row, add: bool) {
    for i in 0..4 {
        let delta = if add {
            value[i]
        } else {
            value[i] - dst[i] / scale[i]
        };
        let candidate = dst[i] + delta * mix[i] * scale[i];
        dst[i] = if mix[i] == 0. { dst[i] } else { candidate };
    }
}
pub(crate) fn transform(poses: [&Skeleton; 4], index: usize, world: &mut [Wide]) {
    let constraints = poses.map(|s| &s.transform_constraints()[index]);
    let d = constraints[0].data(poses[0]);
    let sx = poses.map(Skeleton::scale_x);
    let sy = poses.map(Skeleton::scale_y);
    for &j in d.bones() {
        for prop in d.properties() {
            let src = world[d.source_index()];
            let from: Row = std::array::from_fn(|i| {
                let v = if prop.property == Property::X {
                    (d.offset_x() * src.a[i] + d.offset_y() * src.b[i] + src.x[i]) / sx[i]
                } else {
                    (d.offset_x() * src.c[i] + d.offset_y() * src.d[i] + src.y[i]) / sy[i]
                };
                v - prop.offset
            });
            for to in &prop.to {
                let value = from.map(|v| to.offset + v * to.scale);
                if to.property == Property::X {
                    translate(
                        &mut world[j].x,
                        value,
                        sx,
                        constraints.map(|c| c.mix_x()),
                        d.additive(),
                    );
                } else {
                    translate(
                        &mut world[j].y,
                        value,
                        sy,
                        constraints.map(|c| c.mix_y()),
                        d.additive(),
                    );
                }
            }
        }
    }
}

pub(crate) fn run(ops: &[Op], poses: [&mut Skeleton; 4], world: &mut [Wide]) {
    let refs = poses.each_ref().map(|p| &**p);
    for op in ops {
        match *op {
            Op::Bone(j) => world[j] = fk(refs, j, world),
            Op::Transform(i) => transform(refs, i, world),
            _ => unreachable!("checked by plan selection"),
        }
    }
    for (i, pose) in poses.into_iter().enumerate() {
        for (m, b) in world.iter().zip(pose.bones_mut()) {
            if !b.is_active() {
                continue;
            }
            let local = *b.pose();
            *b.applied_mut() = local;
            m.scatter(b, i);
        }
    }
}
