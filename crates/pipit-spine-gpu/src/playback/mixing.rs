use super::*;

// 每次打断最多保留 2 KiB 的完整轨采样，另有一条正在播放的目标轨。
const MAX_FROZEN: usize = 128;

fn frozen_weight(index: usize, weight: f32, from: f32) -> f32 {
    let scaled = weight * from;
    // 最短弧的参考角不随其权重衰减。来源仍有效时不得因下溢而换参考轨。
    if index == 0 && from > 0.0 {
        scaled.max(f32::MIN_POSITIVE)
    } else {
        scaled
    }
}

impl Spine {
    pub fn is_mixing(&self) -> bool {
        self.transition.is_some()
    }

    /// 覆盖后续切换的固定时长（秒）；None 恢复烘焙规则。与动画速度无关。
    pub fn set_mix_duration(&mut self, duration: Option<f32>) -> Result<()> {
        ensure!(
            duration.is_none_or(|n| n.is_finite() && n >= 0.0),
            "补间时长必须是有限非负数"
        );
        self.mix_override = duration;
        Ok(())
    }

    /// 创建或重启视觉副轨。序号越大层越高，0 保留给主轨。事件、队列、附件和绘制顺序由主轨控制。
    pub fn set_layer(
        &mut self,
        id: u32,
        animation: &str,
        mode: PlayMode,
        opacity: f32,
    ) -> Result<()> {
        ensure!(
            id != 0 && (0.0..=1.0).contains(&opacity),
            "副轨编号或权重无效"
        );
        let clip = self
            .rig
            .animation_index(animation)
            .with_context(|| format!("未知动画 {animation:?}"))?;
        let layer = Layer {
            id,
            track: Track::new(&self.rig, clip, mode),
            opacity,
            weight: 0.0,
        };
        match self.layers.binary_search_by_key(&id, |l| l.id) {
            Ok(i) => self.layers[i] = layer,
            Err(i) => self.layers.insert(i, layer),
        }
        self.reweight();
        Ok(())
    }

    /// 零权重时保留时钟，但不进入姿态、颜色或 GPU 缓冲。
    pub fn set_layer_weight(&mut self, id: u32, opacity: f32) -> Result<()> {
        ensure!((0.0..=1.0).contains(&opacity), "副轨权重无效");
        self.layers
            .iter_mut()
            .find(|l| l.id == id)
            .context("副轨不存在")?
            .opacity = opacity;
        self.reweight();
        Ok(())
    }

    pub fn layer_time(&self, id: u32) -> Option<f32> {
        self.layers
            .iter()
            .find(|l| l.id == id)
            .map(|l| l.track.sample_time())
    }

    pub fn clear_layer(&mut self, id: u32) {
        self.layers.retain(|l| l.id != id);
        self.reweight();
    }

    fn reweight(&mut self) {
        let mut remaining = 1.0;
        for layer in self.layers.iter_mut().rev() {
            layer.weight = layer.opacity * remaining;
            remaining *= 1.0 - layer.opacity;
        }
        self.base_weight = remaining;
    }

    /// 与 CPU 查询和 GPU 完全相同的顺序，不分配，不展开轨内插值。
    pub fn track_samples(&self) -> impl Iterator<Item = TrackSample> + Clone + '_ {
        self.base_samples(self.base_weight).chain(
            self.layers
                .iter()
                .filter(|l| l.weight > 0.0)
                .map(|l| self.sample(&l.track, l.weight)),
        )
    }

    fn sample(&self, track: &Track, weight: f32) -> TrackSample {
        self.rig.clips[track.clip].sample_track(track.sample_time(), weight)
    }

    fn base_samples(&self, base: f32) -> impl Iterator<Item = TrackSample> + Clone + '_ {
        let mut playing = None;
        let mut frozen = &[][..];
        let mut weight = 1.0;
        if let Some(mix) = &self.transition {
            weight = (mix.elapsed / mix.duration).clamp(0.0, 1.0);
            match &mix.source {
                MixSource::Playing(track) => playing = Some(track),
                MixSource::Frozen(samples) => frozen = samples,
            }
        }
        let from = (1.0 - weight) * base;
        let to = weight * base;
        playing
            .into_iter()
            .filter(move |_| from > 0.0)
            .map(move |track| self.sample(track, from))
            .chain(frozen.iter().enumerate().filter_map(move |(i, s)| {
                let weight = frozen_weight(i, s.weight, from);
                (weight > 0.0).then_some(TrackSample { weight, ..*s })
            }))
            .chain((to > 0.0).then(|| self.sample(&self.current, to)))
    }

    pub(super) fn freeze(&self, mix: Transition) -> Vec<TrackSample> {
        let to = (mix.elapsed / mix.duration).clamp(0.0, 1.0);
        let from = 1.0 - to;
        let mut samples = match mix.source {
            MixSource::Playing(track) => vec![self.sample(&track, 1.0)],
            MixSource::Frozen(samples) => samples,
        };
        for (i, sample) in samples.iter_mut().enumerate() {
            sample.weight = frozen_weight(i, sample.weight, from);
        }
        let unmerged = samples.len() + usize::from(to > 0.0);
        samples.retain(|s| s.weight.is_normal());
        if to.is_normal() {
            // 旧列表已去重，只有新目标可能重复。左右帧和轨内系数必须全部相同。
            let target = self.sample(&self.current, to);
            if let Some(s) = samples.iter_mut().find(|s| {
                s.left == target.left && s.right == target.right && s.fraction == target.fraction
            }) {
                s.weight += to;
            } else {
                // 先从旧历史腾位，再插入目标。首轨固定折角，微小的新贡献也有机会累积。
                if samples.len() == MAX_FROZEN {
                    let (index, _) = samples
                        .iter()
                        .enumerate()
                        .skip(1)
                        .min_by(|(_, a), (_, b)| a.weight.total_cmp(&b.weight))
                        .unwrap();
                    samples.remove(index);
                }
                samples.push(target);
            }
        }
        if samples.len() != unmerged {
            let sum: f64 = samples.iter().map(|s| f64::from(s.weight)).sum();
            for s in &mut samples {
                s.weight = ((f64::from(s.weight) / sum) as f32).max(f32::MIN_POSITIVE);
            }
        }
        samples
    }

    pub(super) fn advance_layers(&mut self, distance: f64) {
        for layer in &mut self.layers {
            layer.track.advance_silent(distance);
        }
    }

    pub(super) fn advance_mix(&mut self, delta: f32, distance: f64) {
        let Some(mix) = &mut self.transition else {
            return;
        };
        mix.elapsed += delta;
        if mix.elapsed >= mix.duration {
            self.transition = None;
        } else if let MixSource::Playing(source) = &mut mix.source {
            source.advance_silent(distance);
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct Layer {
    id: u32,
    track: Track,
    opacity: f32,
    weight: f32,
}

impl Track {
    fn advance_silent(&mut self, distance: f64) {
        if self.duration > 0.0 {
            let (loops, phase) = self.step(distance);
            self.time = if loops > 0 && self.mode == PlayMode::Once {
                self.completed = true;
                f64::from(self.duration)
            } else {
                phase
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spine::bake::{BakeSettings, bake, tests::fixture};

    fn mixing_actor() -> Spine {
        let rig = Arc::new(bake(&fixture(), &BakeSettings::default()).unwrap());
        let mut actor = Spine::new(rig, "walk", PlayMode::Loop).unwrap();
        actor.set_mix_duration(Some(1.0)).unwrap();
        actor
    }

    fn frozen_samples(actor: &Spine) -> &[TrackSample] {
        let MixSource::Frozen(samples) = &actor.transition.as_ref().unwrap().source else {
            panic!("expected interrupted transition");
        };
        samples
    }

    #[test]
    fn saturated_history_accumulates_a_repeated_light_target() {
        let mut actor = mixing_actor();
        // 第 n 次将旧权重缩放为 (n-1)/n，再以不同相位加入 1/n，填满等权历史。
        for n in 2..=MAX_FROZEN {
            actor.play("attack", PlayMode::Loop).unwrap();
            actor.advance(1.0 / n as f32);
        }
        actor.play("die", PlayMode::Loop).unwrap();
        let history = frozen_samples(&actor);
        assert_eq!(history.len(), MAX_FROZEN);
        assert!(history.iter().all(|s| s.weight > 0.007));
        let anchor = history[0];
        let target = actor.rig.clips[actor.current.clip].sample_track(0.001, 0.0);
        let mut weight = 0.0;
        for n in 1..=10_000 {
            actor.advance(0.001);
            actor.play("die", PlayMode::Loop).unwrap();
            let history = frozen_samples(&actor);
            assert!(history.len() <= MAX_FROZEN);
            assert_eq!(
                TrackSample {
                    weight: anchor.weight,
                    ..history[0]
                },
                anchor
            );
            assert!(history.iter().all(|s| s.weight.is_normal()));
            let total: f64 = history.iter().map(|s| f64::from(s.weight)).sum();
            assert!((total - 1.0).abs() < 1e-6);
            let last = *history.last().unwrap();
            assert_eq!(
                TrackSample {
                    weight: 0.0,
                    ..last
                },
                target
            );
            let next = last.weight;
            // 接近 1 时单步增量可小于一个 f32 ULP，检查单调不减和整条收敛曲线。
            assert!(next >= weight);
            assert!((f64::from(next) - (1.0 - 0.999_f64.powi(n))).abs() < 1e-5);
            weight = next;
        }
        println!("{MAX_FROZEN} frozen, 10000 interruptions: target={weight}");
    }

    #[test]
    fn ten_thousand_interruptions_bound_history_pose_work_and_uploads() {
        let mut actor = mixing_actor();
        let mut batch = crate::gpu::Batch::default();
        let mut work = 0;
        for i in 0..10_000 {
            let before = actor.bone_matrix("root").unwrap();
            actor
                .play(if i % 2 == 0 { "attack" } else { "walk" }, PlayMode::Loop)
                .unwrap();
            let frozen = actor.bone_matrix("root").unwrap();
            assert!((frozen.world_x - before.world_x).abs() < 0.00001);
            if i > 0 {
                let samples = frozen_samples(&actor);
                assert!(samples.len() <= 2);
                assert!(samples.iter().all(|s| s.weight.is_normal()));
                work += samples.len();
            }
            actor.advance(0.25);
            batch.clear();
            let offset = batch.push(&actor) as usize;
            batch.finish(1);
            assert!(batch.words()[offset].y <= 3.0);
            assert!(batch.words().len() <= 6 + actor.rig().slots.len());
        }
        assert!(work <= 2 * 10_000);
    }

    #[test]
    fn distinct_interruptions_keep_the_angle_anchor_even_after_underflow() {
        let mut actor = mixing_actor();
        actor.play("attack", PlayMode::Loop).unwrap();
        actor.advance(0.5);
        let first = actor.track_samples().next().unwrap();
        let mut peak = 0;
        for i in 1..=1024 {
            actor.play("attack", PlayMode::Loop).unwrap();
            let samples = frozen_samples(&actor);
            peak = peak.max(samples.len());
            assert_eq!(
                TrackSample {
                    weight: first.weight,
                    ..samples[0]
                },
                first
            );
            assert!(samples[0].weight.is_normal());
            assert!((samples.iter().map(|s| s.weight).sum::<f32>() - 1.0).abs() < 0.00001);
            actor.advance(i as f32 / 2048.0);
        }
        assert_eq!(peak, MAX_FROZEN);
        assert_eq!(
            actor.track_samples().next().unwrap().weight,
            f32::MIN_POSITIVE
        );
    }

    #[test]
    fn interrupted_mixes_keep_first_sample_order_and_exact_weights() {
        let mut actor = mixing_actor();
        actor.play("attack", PlayMode::Loop).unwrap();
        for i in 1..100 {
            actor.advance(0.001 * i as f32);
            let frozen: Vec<_> = actor.track_samples().collect();
            actor
                .play(if i % 2 == 0 { "attack" } else { "walk" }, PlayMode::Loop)
                .unwrap();
            assert!(actor.track_samples().eq(frozen.iter().copied()));
            let weight = i as f32 / 128.0;
            actor.advance(weight);
            let mut reference = Vec::new();
            for sample in frozen {
                let w = sample.weight * (1.0 - weight);
                if w > 0.0 {
                    reference.push(TrackSample {
                        weight: w,
                        ..sample
                    });
                }
            }
            reference.push(actor.sample(&actor.current, weight));
            assert!(actor.track_samples().eq(reference));
        }
    }
}
