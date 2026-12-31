use super::*;

/// GPU 单轨记录：(左帧、右帧、轨内插值系数、跨轨权重)。烘焙帧号小于 2²⁴。
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct TrackSample {
    pub left: f32,
    pub right: f32,
    pub fraction: f32,
    pub weight: f32,
}

impl BakedClip {
    pub fn sample_track(&self, time: f32, weight: f32) -> TrackSample {
        let [a, b] = self.sample_frames(time);
        TrackSample {
            left: a.frame as f32,
            right: b.frame as f32,
            fraction: b.weight,
            weight,
        }
    }
}

impl TrackSample {
    fn interpolate(self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.fraction
    }

    pub(crate) fn slot_color(self, rig: &BakedRig, slot: usize) -> [f32; 4] {
        let color = |frame: f32| rig.slot_colors[frame as usize * rig.slots.len() + slot];
        let (a, b) = (color(self.left), color(self.right));
        std::array::from_fn(|i| self.interpolate(a[i], b[i]) * self.weight)
    }

    fn sample(self, rig: &BakedRig, bone: usize) -> GpuBoneLocal {
        let local = |frame: f32| rig.bone_locals[frame as usize * rig.bones.len() + bone];
        let a = local(self.left);
        if self.fraction == 0.0 {
            return a;
        }
        let b = local(self.right);
        GpuBoneLocal {
            x: self.interpolate(a.x, b.x),
            y: self.interpolate(a.y, b.y),
            rotation: self.interpolate(a.rotation, b.rotation),
            shear_x: self.interpolate(a.shear_x, b.shear_x),
            shear_y: self.interpolate(a.shear_y, b.shear_y),
            scale_x: self.interpolate(a.scale_x, b.scale_x),
            scale_y: self.interpolate(a.scale_y, b.scale_y),
        }
    }
}

impl BakedRig {
    /// 先插值每条轨的连续角度，再以首个有效轨为基准做最短弧混合。
    /// 输入应来自同一骨架，至少一轨有效，权重和为 1。
    pub fn bone_world_tracks(
        &self,
        bone: usize,
        tracks: impl Iterator<Item = TrackSample> + Clone,
    ) -> GpuBoneMatrix {
        self.solve_chain(bone, |i| self.track_local(i, tracks.clone()))
    }

    pub(crate) fn track_local(
        &self,
        bone: usize,
        tracks: impl Iterator<Item = TrackSample>,
    ) -> BonePose {
        self.blend_local(
            bone,
            tracks
                .filter(|s| s.weight > 0.0)
                .map(|s| (s.sample(self, bone), s.weight)),
        )
    }

    pub(super) fn blend_local(
        &self,
        bone: usize,
        mut samples: impl Iterator<Item = (GpuBoneLocal, f32)>,
    ) -> BonePose {
        let (reference, weight) = samples.next().expect("姿态必须有样本");
        let mut pose = BonePose {
            x: reference.x * weight,
            y: reference.y * weight,
            rotation: reference.rotation,
            scale_x: reference.scale_x * weight,
            scale_y: reference.scale_y * weight,
            shear_x: reference.shear_x,
            shear_y: reference.shear_y,
            inherit: self.bones[bone].inherit,
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            world_x: 0.0,
            world_y: 0.0,
        };
        for (sample, weight) in samples {
            pose.x += sample.x * weight;
            pose.y += sample.y * weight;
            pose.rotation += angle_delta(sample.rotation, reference.rotation) * weight;
            pose.shear_x += angle_delta(sample.shear_x, reference.shear_x) * weight;
            pose.scale_x += sample.scale_x * weight;
            pose.scale_y += sample.scale_y * weight;
            pose.shear_y += angle_delta(sample.shear_y, reference.shear_y) * weight;
        }
        pose
    }
}
