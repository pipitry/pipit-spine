//! Independent lanes, no horizontal reductions or target-specific intrinsics.
use crate::{
    Inherit,
    world::{Wide, compose},
};
use std::array::from_fn;
pub(crate) type Row = [f32; 4];
#[derive(Clone, Copy)]
pub(crate) struct Local {
    pub x: Row,
    pub y: Row,
    pub rotation: Row,
    pub sx: Row,
    pub sy: Row,
    pub hx: Row,
    pub hy: Row,
}

impl Local {
    pub fn scatter(&self, b: &mut crate::Bone, k: usize) {
        b.set_position(self.x[k], self.y[k]);
        b.set_rotation(self.rotation[k]);
        b.set_scale_xy(self.sx[k], self.sy[k]);
        b.set_shear_x(self.hx[k]);
        b.set_shear_y(self.hy[k]);
    }
}
// Reduce to [-pi/4,pi/4]. Splitting pi/2 avoids cancellation at quadrant edges.
#[inline(never)]
pub(crate) fn sin_cos_4(r: Row) -> (Row, Row) {
    let n = r.map(|x| (x * std::f32::consts::FRAC_2_PI).round_ties_even());
    let (mut sin, mut cos) = polynomial(r, n);
    for i in 0..4 {
        let (s, c) = (sin[i], cos[i]);
        let q = n[i] as i32;
        let (a, b) = if q & 1 == 0 { (s, c) } else { (c, -s) };
        sin[i] = if q & 2 == 0 { a } else { -a };
        cos[i] = if q & 2 == 0 { b } else { -b };
    }
    for i in 0..4 {
        if r[i].abs() > 8192. || !r[i].is_finite() {
            (sin[i], cos[i]) = r[i].sin_cos();
        }
    }
    (sin, cos)
}
// Keep the quadrant selects out of the arithmetic kernel. Inlining them
// into the Horner chain can make LLVM scalarize all four lanes on arm64.
#[inline(never)]
fn polynomial(r: Row, n: Row) -> (Row, Row) {
    let mut sin = [0.; 4];
    let mut cos = [0.; 4];
    for i in 0..4 {
        let x = n[i].mul_add(
            4.371_139e-8,
            n[i].mul_add(-std::f32::consts::FRAC_PI_2, r[i]),
        );
        let z = x * x;
        sin[i] = (-2.505_211e-8_f32)
            .mul_add(z, 2.755_731_9e-6)
            .mul_add(z, -0.000_198_412_7)
            .mul_add(z, 0.008_333_334)
            .mul_add(z, -0.166_666_67)
            .mul_add(x * z, x);
        cos[i] = (-2.755_732e-7_f32)
            .mul_add(z, 0.000_024_801_588)
            .mul_add(z, -0.001_388_888_9)
            .mul_add(z, 0.041_666_668)
            .mul_add(z, -0.5)
            .mul_add(z, 1.);
    }
    (sin, cos)
}
fn basis(l: Local) -> Wide {
    let x = from_fn(|i| (l.rotation[i] + l.hx[i]).to_radians());
    let (s, c) = sin_cos_4(x);
    let y: Row = from_fn(|i| (l.rotation[i] + 90. + l.hy[i]).to_radians());
    let (t, u) = if l.hx == [0.; 4] && l.hy == [0.; 4] {
        // Keep the rounding of the second angle in the official solver, even
        // on long bone chains. First order correction for the tiny residual.
        let d: Row = from_fn(|i| (y[i] - x[i] - std::f32::consts::FRAC_PI_2) + 4.371_139e-8);
        if d.iter().all(|v| v.abs() < 1e-5) {
            (
                from_fn(|i| (-s[i]).mul_add(d[i], c[i])),
                from_fn(|i| (-c[i]).mul_add(d[i], -s[i])),
            )
        } else {
            sin_cos_4(y)
        }
    } else {
        sin_cos_4(y)
    };
    Wide {
        a: from_fn(|i| c[i] * l.sx[i]),
        b: from_fn(|i| u[i] * l.sy[i]),
        c: from_fn(|i| s[i] * l.sx[i]),
        d: from_fn(|i| t[i] * l.sy[i]),
        x: l.x,
        y: l.y,
    }
}

pub(crate) fn fk(mut l: Local, parent: Option<Wide>, inherit: Inherit, sy: f32) -> Wide {
    let mut m = if let Some(p) = parent {
        if inherit == Inherit::Normal {
            return compose(p, basis(l));
        }
        let mut m = if inherit == Inherit::OnlyTranslation {
            basis(l)
        } else {
            let (s, c) = sin_cos_4(l.rotation.map(f32::to_radians));
            l.rotation = [0.; 4];
            let mut unit = p;
            for i in 0..4 {
                let x = p.a[i].mul_add(c[i], p.b[i] * s[i]);
                let y = p.c[i].mul_add(c[i], p.d[i] * s[i]) * sy;
                let norm = x.mul_add(x, y * y);
                let (a, b) = if norm > 1e-24 && norm.is_finite() {
                    let inv = 1. / norm.sqrt();
                    (x * inv, y * inv)
                } else {
                    (c[i], s[i])
                };
                let reflect =
                    inherit == Inherit::NoScale && (p.a[i] * p.d[i] - p.b[i] * p.c[i]) * sy < 0.;
                unit.a[i] = a;
                unit.c[i] = b;
                unit.b[i] = if reflect { b } else { -b };
                unit.d[i] = if reflect { -a } else { a };
            }
            compose(unit, basis(l))
        };
        for i in 0..4 {
            m.x[i] = p.a[i].mul_add(l.x[i], p.b[i] * l.y[i]) + p.x[i];
            m.y[i] = p.c[i].mul_add(l.x[i], p.d[i] * l.y[i]) + p.y[i];
        }
        m
    } else {
        let mut m = basis(l);
        for y in &mut m.y {
            *y *= sy;
        }
        m
    };
    for i in 0..4 {
        m.c[i] *= sy;
        m.d[i] *= sy;
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trig_matches_reference() {
        for k in -4000..4000 {
            let x = from_fn(|i| (k * 4 + i as i32) as f32 * 0.41);
            let (s, c) = sin_cos_4(x);
            for i in 0..4 {
                let (a, b) = f64::from(x[i]).sin_cos();
                assert!((s[i] - a as f32).abs() < 1.3e-7 && (c[i] - b as f32).abs() < 1.3e-7);
            }
        }
    }
}
