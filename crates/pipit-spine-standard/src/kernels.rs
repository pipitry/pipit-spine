//! Specializations are selected once, against immutable data and channels.
use crate::{
    AttachmentData, Inherit, MeshVertices, PositionMode, RotateMode, Skeleton,
    TransformProperty as Prop, UpdateCacheItem as Op,
    simd::{Local, Row},
    world::Wide,
};
use std::array::from_fn;

pub(crate) fn eligible(s: &Skeleton, animated: &[bool]) -> bool {
    let data = s.data();
    let mut written = vec![false; s.bones().len()];
    for &op in s.update_cache_items() {
        match op {
            Op::Bone(j) => {
                if !s.bones()[j].is_active()
                    || s.bones()[j].inherit() == Inherit::NoRotationOrReflection
                    || written[j]
                {
                    return false;
                }
            }
            Op::Ik(i) => {
                let d = &data.ik_constraints()[i];
                let &[a, b] = d.bones() else { return false };
                let p = &data.bones()[a];
                let c = &data.bones()[b];
                if p.parent_index().is_none()
                    || c.parent_index() != Some(a)
                    || p.inherit() != Inherit::Normal
                    || c.inherit() != Inherit::Normal
                    || animated[a]
                    || animated[b]
                    || p.scale_x() != 1.
                    || p.scale_y() != 1.
                    || c.scale_x() != 1.
                    || c.length() < 1e-5
                    || c.x() < 1e-5
                    || c.y() != 0.
                    || p.shear_x() != 0.
                    || p.shear_y() != 0.
                    || d.stretch()
                    || d.compress()
                    || written[a]
                    || written[b]
                {
                    return false;
                }
            }
            Op::Transform(i) => {
                let d = &data.transform_constraints()[i];
                if d.local_source()
                    || d.local_target()
                    || d.clamp()
                    || d.properties().iter().any(|p| {
                        !matches!(p.property, Prop::X | Prop::Y)
                            || p.to
                                .iter()
                                .any(|t| !matches!(t.property, Prop::X | Prop::Y))
                    })
                {
                    return false;
                }
                for &b in d.bones() {
                    written[b] = true;
                }
            }
            Op::Physics(i) => {
                let d = &data.physics_constraints()[i];
                if d.rotate() != 0.
                    || d.scale_x() != 0.
                    || d.shear_x() != 0.
                    || d.step() <= 0.
                    || d.limit() < 0.
                {
                    return false;
                }
                written[d.bone_index()] = true;
            }
            Op::Path(i) => {
                let d = &data.path_constraints()[i];
                let &[b] = d.bones() else { return false };
                if d.rotate_mode() != RotateMode::Tangent
                    || d.position_mode() != PositionMode::Percent
                    || d.offset_rotation() != 0.
                    || !(0.0..=1.0).contains(&d.position())
                {
                    return false;
                }
                let Some(AttachmentData::Path(path)) =
                    s.slots()[d.slot_index()].applied_attachment()
                else {
                    return false;
                };
                if path.closed()
                    || !path.constant_speed()
                    || !matches!(path.vertices(),MeshVertices::Unweighted(v) if v.len()==6)
                {
                    return false;
                }
                written[b] = true;
            }
            Op::Slider(_) => return false,
        }
    }
    true
}

// Two rigid links, solved in grandparent coordinates. Keep transcendental
// operations scalar; the inverse, reach, mix and following FK operate in packs.
pub(crate) fn ik(s: &Skeleton, i: usize, locals: &mut [Local], world: &[Wide]) {
    let d = &s.data().ik_constraints()[i];
    let a = d.bones()[0];
    let b = d.bones()[1];
    let Some(parent) = s.bones()[a].parent_index() else {
        return;
    };
    let p = world[parent];
    let goal = world[d.target_index()];
    let l1 = locals[b].x[0];
    let l2 = s.data().bones()[b].length();
    let soft = d.softness();
    let mut x = [0.; 4];
    let mut y = [0.; 4];
    let mut cosine = [0.; 4];
    for k in 0..4 {
        let det = p.a[k] * p.d[k] - p.b[k] * p.c[k];
        let inv = if det.abs() <= 1e-5 { 0. } else { det.recip() };
        let dx = goal.x[k] - p.x[k];
        let dy = goal.y[k] - p.y[k];
        let mut tx = (dx * p.d[k] - dy * p.b[k]) * inv - locals[a].x[k];
        let mut ty = (dy * p.a[k] - dx * p.c[k]) * inv - locals[a].y[k];
        if soft > 0. {
            let r = (tx * tx + ty * ty).sqrt();
            let excess = r - l1 - l2 + soft;
            if excess > 0. && r > 0. {
                let v = (excess / (2. * soft)).min(1.) - 1.;
                let pull = (excess - soft * (1. - v * v)) / r;
                tx -= tx * pull;
                ty -= ty * pull;
            }
        }
        x[k] = tx;
        y[k] = ty;
        cosine[k] = ((tx * tx + ty * ty - l1 * l1 - l2 * l2) / (2. * l1 * l2)).clamp(-1., 1.);
    }
    let bend = if d.bend_direction() < 0 { -1. } else { 1. };
    let elbow = cosine.map(|v| v.acos() * bend);
    let shoulder: Row = from_fn(|k| {
        let u = l1 + l2 * cosine[k];
        let v = l2 * elbow[k].sin();
        (y[k] * u - x[k] * v).atan2(x[k] * u + y[k] * v)
    });
    for (j, angle) in [(a, shoulder), (b, elbow)] {
        let pose = &mut locals[j];
        for (k, v) in angle.iter().enumerate() {
            let delta = v.to_degrees() - pose.hx[k] - pose.rotation[k];
            let short = delta - 360. * ((delta + 180.) / 360.).floor();
            pose.rotation[k] += short * d.mix();
        }
    }
}

#[derive(Default, Clone)]
struct Axis {
    anchor: Row,
    offset: Row,
    lag: Row,
    velocity: Row,
}
impl Axis {
    fn integrate(
        &mut self,
        position: &mut Row,
        force: f32,
        weight: f32,
        d: &crate::PhysicsConstraintData,
        dt: f32,
        remaining: f32,
    ) {
        if weight <= 0. {
            return;
        }
        let clamp = d.limit() * dt;
        let h = d.step();
        let damp = d.damping().powf(60. * h);
        for (k, &p) in position.iter().enumerate() {
            let impulse = (self.anchor[k] - p) * d.inertia();
            self.offset[k] += impulse.clamp(-clamp, clamp);
        }
        let before = self.offset;
        self.anchor = *position;
        let mut t = remaining;
        while t >= h {
            for k in 0..4 {
                self.velocity[k] +=
                    (force - self.offset[k] * d.strength()) * (h * d.mass_inverse());
                self.offset[k] += self.velocity[k] * h;
                self.velocity[k] *= damp;
            }
            t -= h;
        }
        if remaining >= h {
            self.lag = from_fn(|k| self.offset[k] - before[k]);
        }
        let z = 1. - t / h;
        for (k, p) in position.iter_mut().enumerate() {
            *p += (self.offset[k] - self.lag[k] * z) * d.mix() * weight;
        }
    }
}
#[derive(Default, Clone)]
pub(crate) struct Spring {
    axes: [Axis; 2],
    started: bool,
    remaining: f32,
}
impl Spring {
    pub fn update(&mut self, s: &Skeleton, i: usize, w: &mut [Wide], dt: f32) {
        let d = &s.data().physics_constraints()[i];
        if d.mix() == 0. {
            return;
        }
        let m = &mut w[d.bone_index()];
        let step = d.step();
        self.remaining = (self.remaining + dt).min(step * 4096.);
        if !self.started {
            self.axes[0].anchor = m.x;
            self.axes[1].anchor = m.y;
            self.started = true;
            return;
        }
        let scale = s.data().reference_scale();
        self.axes[0].integrate(&mut m.x, scale * d.wind(), d.x(), d, dt, self.remaining);
        self.axes[1].integrate(
            &mut m.y,
            -scale * d.gravity() * s.scale_y(),
            d.y(),
            d,
            dt,
            self.remaining,
        );
        while self.remaining >= step {
            self.remaining -= step;
        }
    }
}

// One open cubic, percentage distance, tangent orientation. Arc length is
// measured in world space, not in the undeformed attachment.
pub(crate) fn path(s: &Skeleton, i: usize, w: &mut [Wide]) {
    let d = &s.data().path_constraints()[i];
    let slot = &s.slots()[d.slot_index()];
    let Some(AttachmentData::Path(a)) = slot.applied_attachment() else {
        return;
    };
    let MeshVertices::Unweighted(v) = a.vertices() else {
        return;
    };
    let m = w[slot.bone_index()];
    let points: [_; 4] = from_fn(|j| m.point([v[j + 1][0]; 4], [v[j + 1][1]; 4]));
    let b = &mut w[d.bones()[0]];
    for k in 0..4 {
        let curve = points.map(|[x, y]| [x[k], y[k]]);
        let [x, y, r] = tangent(curve, d.position());
        b.x[k] += (x - b.x[k]) * d.mix_x();
        b.y[k] += (y - b.y[k]) * d.mix_y();
        let angle = r - b.c[k].atan2(b.a[k]);
        let (sin, cos) = ((angle.sin().atan2(angle.cos())) * d.mix_rotate()).sin_cos();
        (b.a[k], b.c[k]) = (cos * b.a[k] - sin * b.c[k], sin * b.a[k] + cos * b.c[k]);
        (b.b[k], b.d[k]) = (cos * b.b[k] - sin * b.d[k], sin * b.b[k] + cos * b.d[k]);
    }
}
fn tangent([a, b, c, d]: [[f32; 2]; 4], fraction: f32) -> [f32; 3] {
    let mut delta = [0.; 2];
    let mut acc = [0.; 2];
    let mut jerk = [0.; 2];
    for i in 0..2 {
        let q = (a[i] - 2. * b[i] + c[i]) * 0.03;
        jerk[i] = ((b[i] - c[i]) * 3. - a[i] + d[i]) * 0.006;
        acc[i] = 2. * q + jerk[i];
        delta[i] = (b[i] - a[i]) * 0.3 + q + jerk[i] * (1. / 6.);
    }
    let mut total = 0.;
    let cum: [f32; 10] = from_fn(|_| {
        total += (delta[0] * delta[0] + delta[1] * delta[1]).sqrt();
        for i in 0..2 {
            delta[i] += acc[i];
            acc[i] += jerk[i];
        }
        total
    });
    let length = fraction * total;
    let j = cum.partition_point(|x| *x < length).min(9);
    let start = if j == 0 { 0. } else { cum[j - 1] };
    let t = 0.1 * (j as f32 + (length - start) / (cum[j] - start).max(1e-5));
    let u = 1. - t;
    let p: [f32; 2] = from_fn(|i| {
        a[i] * (u * u * u)
            + b[i] * (u * (u * t * 3.))
            + c[i] * (u * t * 3. * t)
            + d[i] * (t * t * t)
    });
    let v: [f32; 2] = from_fn(|i| {
        if t < 0.001 {
            b[i] - a[i]
        } else {
            p[i] - (a[i] * (u * u) + b[i] * (u * t) * 2. + c[i] * (t * t))
        }
    });
    [p[0], p[1], v[1].atan2(v[0])]
}
