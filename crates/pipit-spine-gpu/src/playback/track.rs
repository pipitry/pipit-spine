use super::*;
use crate::spine::bake::BakedClip;

impl Track {
    pub(super) fn new(rig: &BakedRig, clip: usize, mode: PlayMode) -> Self {
        let animation = &rig.clips[clip];
        let mut track = Self {
            clip,
            time: 0.0,
            duration: animation.duration,
            next_event: f32::INFINITY,
            event_index: 0,
            ordered_events: u32::try_from(animation.events.len()).is_ok()
                && animation.events.is_sorted_by(|a, b| a.time <= b.time),
            mode,
            completed: false,
        };
        track.locate_event(&animation.events);
        track
    }

    // 仅前景轨道派发事件。无序的自制片段仍按原始顺序逐条过滤。
    fn locate_event(&mut self, events: &[AnimationEvent]) {
        self.next_event = if self.ordered_events {
            let index = events.partition_point(|e| f64::from(e.time) <= self.time);
            self.event_index = index as u32;
            events.get(index).map_or(f32::INFINITY, |e| e.time)
        } else {
            f32::NEG_INFINITY
        };
    }

    #[inline]
    pub(super) fn step(&self, distance: f64) -> (usize, f64) {
        let d = f64::from(self.duration);
        // 先取余再加旧相位，极大步长不会抹去旧相位。圈数只用于事件预算和判断跨界。
        let (loops, tail) = if distance < d {
            (0, distance)
        } else {
            ((distance / d) as usize, distance % d)
        };
        // 切队时来源轨可恰在末帧，直接从零计尾数，避免先加再减周期损失精度。
        if self.time == d {
            return (loops.saturating_add(1), tail);
        }
        let total = self.time + tail;
        if total >= d {
            (loops.saturating_add(1), total - d)
        } else {
            (loops, total)
        }
    }
}

impl Spine {
    /// 每次调用都从 0 开始播放，并清除旧队列。无效名称不会改变任何状态。
    pub fn play(&mut self, animation: &str, mode: PlayMode) -> Result<()> {
        self.play_internal(animation, mode, false)
    }

    /// 对象池复用、受伤等需要立即刷新姿态时使用；丢弃所有旧补间。
    pub fn play_immediately(&mut self, animation: &str, mode: PlayMode) -> Result<()> {
        self.play_internal(animation, mode, true)
    }

    fn play_internal(&mut self, animation: &str, mode: PlayMode, immediate: bool) -> Result<()> {
        let clip = self
            .rig
            .animation_index(animation)
            .with_context(|| format!("未知动画 {animation:?}"))?;
        self.queue.clear();
        // 同帧被替换且尚未派发的旧 Start/零秒事件不再传给业务。
        self.pending.clear();
        self.start(clip, mode, immediate);
        Ok(())
    }

    fn start(&mut self, clip: usize, mode: PlayMode, immediate: bool) {
        let duration = if immediate {
            0.0
        } else {
            self.mix_override
                .unwrap_or_else(|| self.rig.mix_duration(self.current.clip, clip).unwrap())
        };
        self.transition = if duration > 0.0 {
            let source = if let Some(mix) = self.transition.take() {
                MixSource::Frozen(self.freeze(mix))
            } else {
                MixSource::Playing(self.current.clone())
            };
            Some(Transition {
                source,
                elapsed: 0.0,
                duration,
            })
        } else {
            None
        };
        self.current = Track::new(&self.rig, clip, mode);
        self.emit_started();
    }

    /// 在当前动画的下一次结束/循环边界播放；剩余帧时间继续推进新动画。
    pub fn queue(&mut self, animation: &str, mode: PlayMode) -> Result<()> {
        let clip = self
            .rig
            .animation_index(animation)
            .with_context(|| format!("未知动画 {animation:?}"))?;
        self.queue.push_back((clip, mode));
        Ok(())
    }

    pub fn clear_queue(&mut self) {
        self.queue.clear();
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    pub fn set_speed(&mut self, speed: f32) -> Result<()> {
        ensure!(
            speed.is_finite() && speed >= 0.0,
            "播放速度必须是有限非负数"
        );
        self.speed = speed;
        Ok(())
    }

    /// 定位不补发历史事件，并取消过渡；保留队列与外观。
    pub fn seek(&mut self, time: f32) -> Result<()> {
        ensure!(time.is_finite() && time >= 0.0, "播放时间必须是有限非负数");
        let duration = self.rig.clips[self.current.clip].duration;
        self.current.time = f64::from(if self.current.mode == PlayMode::Loop && duration > 0.0 {
            time % duration
        } else {
            time.min(duration)
        });
        self.current.completed = self.current.mode == PlayMode::Once && time >= duration;
        self.current
            .locate_event(&self.rig.clips[self.current.clip].events);
        self.transition = None;
        self.pending.clear();
        Ok(())
    }

    pub(super) fn emit_started(&mut self) {
        let clip = &self.rig.clips[self.current.clip];
        self.pending.push(PlaybackEvent::Started {
            animation: clip.name.clone(),
        });
        let mut sink = Events {
            left: EVENT_BUDGET - 1,
            emit: |e| self.pending.push(e),
        };
        sink.zero_keys(clip, &self.current);
    }

    /// 推进引擎时间。含待发事件每次最多派发 `EVENT_BUDGET` 条；超额丢尾而不拖慢时钟。
    /// 非有限或负 delta 被忽略。宿主每步只需调用一次 advance 或 advance_with。
    pub fn advance(&mut self, delta: f32) -> Vec<PlaybackEvent> {
        let mut events = Vec::new();
        self.advance_with(delta, |e| events.push(e));
        events
    }

    /// ECS 直接写消息，无事件的常见路径不构造、遍历返回容器。
    #[inline]
    pub fn advance_with(&mut self, delta: f32, emit: impl FnMut(PlaybackEvent)) {
        if self.paused || !delta.is_finite() || delta <= 0.0 {
            self.pending.drain(..).take(EVENT_BUDGET).for_each(emit);
            return;
        }
        let distance = self.advance_distance(delta);
        self.advance_layers(distance);
        if !self.advance_without_events(delta, distance) {
            self.advance_across_keys(delta, distance, emit);
        }
    }

    // 整步只按输入精度舍入一次（如 0.08 × 25 = 2），不随排队片段的周期变化。
    #[inline]
    fn advance_distance(&self, delta: f32) -> f64 {
        let scaled = delta * self.speed;
        if scaled.is_finite() {
            f64::from(scaled)
        } else {
            f64::from(delta) * f64::from(self.speed)
        }
    }

    /// 返回 false 时未改动轨道，调用方仍须走完整路径。
    #[inline(always)]
    fn advance_without_events(&mut self, delta: f32, distance: f64) -> bool {
        if !self.pending.is_empty() {
            return false;
        }
        // 绝大多数帧不跨循环、队列或事件边界。
        let track = &self.current;
        if !track.completed && track.duration > 0.0 {
            let (loops, next) = track.step(distance);
            if loops == 0 && next < f64::from(track.next_event) {
                self.current.time = next;
                if self.transition.is_some() {
                    self.advance_mix(delta, distance);
                }
                return true;
            }
        }
        false
    }

    #[inline(never)]
    fn advance_across_keys(&mut self, delta: f32, distance: f64, emit: impl FnMut(PlaybackEvent)) {
        let mut events = Events {
            left: EVENT_BUDGET,
            emit,
        };
        events.drain(&mut self.pending);
        // 只有切换补间时才按距离占比分摊墙钟。零速也要推进整步补间。
        let wall_time = |part: f64| {
            if part == distance {
                delta
            } else {
                (f64::from(delta) * part / distance) as f32
            }
        };
        let mut remaining = distance;
        loop {
            let duration = self.current.duration;
            if !self.current.completed && duration > 0.0 {
                let clip = &self.rig.clips[self.current.clip];
                let (loops, next) = self.current.step(remaining);
                if loops == 0 {
                    events.window(&mut self.current, clip, next);
                    break;
                }
                if self.current.mode == PlayMode::Loop && self.queue.is_empty() {
                    events.loops(&mut self.current, clip, loops, next);
                    break;
                }
                // Once 停在末帧但未切段时，来源轨仍和副轨一样走完整步。
                let used = f64::from(duration) - self.current.time;
                events.window(&mut self.current, clip, f64::from(duration));
                if !self.queue.is_empty() {
                    self.advance_mix(wall_time(used), used);
                    remaining -= used;
                }
            }
            if !self.current.completed {
                events.complete(self.animation(), self.current.mode);
                self.current.completed = true;
            }
            let Some((clip, mode)) = self.queue.pop_front() else {
                break;
            };
            self.start(clip, mode, false);
            events.drain(&mut self.pending);
            if remaining <= 0.0 && distance > 0.0 {
                return;
            }
        }
        self.advance_mix(wall_time(remaining), remaining);
    }
}

/// 单次调用派发的上限，含 Started、零秒键和 Completed。与跨过的圈数无关。
pub const EVENT_BUDGET: usize = 256;

struct Events<F> {
    left: usize,
    emit: F,
}

impl<F: FnMut(PlaybackEvent)> Events<F> {
    fn drain(&mut self, pending: &mut Vec<PlaybackEvent>) {
        let count = pending.len().min(self.left);
        self.left -= count;
        pending.drain(..).take(count).for_each(&mut self.emit);
    }

    fn complete(&mut self, name: &str, mode: PlayMode) {
        if self.left > 0 {
            self.left -= 1;
            (self.emit)(PlaybackEvent::Completed {
                animation: name.to_owned(),
                looping: mode == PlayMode::Loop,
            });
        }
    }

    fn zero_keys(&mut self, clip: &BakedClip, track: &Track) {
        let events = if track.ordered_events {
            &clip.events[..track.event_index as usize]
        } else {
            &clip.events
        };
        self.cues(clip, events.iter().filter(|e| e.time == 0.0));
    }

    fn cues<'a>(&mut self, clip: &BakedClip, cues: impl Iterator<Item = &'a AnimationEvent>) {
        for event in cues.take(self.left) {
            self.left -= 1;
            (self.emit)(PlaybackEvent::Event {
                animation: clip.name.clone(),
                event: event.clone(),
            });
        }
    }

    fn window(&mut self, track: &mut Track, clip: &BakedClip, end: f64) {
        if f64::from(track.next_event) <= end {
            if track.ordered_events {
                let rest = &clip.events[track.event_index as usize..];
                let count = rest.partition_point(|e| f64::from(e.time) <= end);
                self.cues(clip, rest[..count].iter());
                track.event_index += count as u32;
                track.next_event = rest.get(count).map_or(f32::INFINITY, |e| e.time);
            } else {
                self.cues(
                    clip,
                    clip.events
                        .iter()
                        .filter(|e| f64::from(e.time) > track.time && f64::from(e.time) <= end),
                );
            }
        }
        track.time = end;
    }

    fn loops(&mut self, track: &mut Track, clip: &BakedClip, loops: usize, end: f64) {
        for _ in 0..loops.min(self.left) {
            self.window(track, clip, f64::from(track.duration));
            self.complete(&clip.name, PlayMode::Loop);
            track.time = 0.0;
            track.locate_event(&clip.events);
            self.zero_keys(clip, track);
            if self.left == 0 {
                break;
            }
        }
        if self.left == 0 {
            track.time = end;
            track.locate_event(&clip.events);
        } else {
            self.window(track, clip, end);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spine::bake::{BakeSettings, bake, tests::fixture};

    fn scaled_actor() -> Spine {
        scaled_clips([0.75, 1.25, 1.0], PlayMode::Loop)
    }

    fn scaled_clips(durations: [f32; 3], mode: PlayMode) -> Spine {
        let mut data = fixture();
        for (clip, duration) in data.animations.iter_mut().zip(durations) {
            clip.duration = duration;
        }
        let rig = Arc::new(bake(&data, &BakeSettings::default()).unwrap());
        let mut actor = Spine::new(rig, "walk", mode).unwrap();
        actor.set_speed(25.0).unwrap();
        actor.set_mix_duration(Some(1.0)).unwrap();
        actor
    }

    fn assert_queued_steps(actor: Spine, expected: &[PlaybackEvent]) {
        for steps in [&[0.08_f32][..], &[0.04, 0.04]] {
            let mut player = actor.clone();
            let events: Vec<_> = steps.iter().flat_map(|&dt| player.advance(dt)).collect();
            assert_eq!(events, expected, "{steps:?}");
            assert_eq!(player.animation(), "die");
            assert_eq!(player.current.time, 0.0);
            assert_eq!(player.time(), 0.0);
            assert!(player.queue.is_empty());
        }
    }

    #[test]
    fn queued_steps_preserve_mid_clip_phase() {
        let mut actor = scaled_clips([0.35, 1.37, 0.28], PlayMode::Once);
        actor.queue("attack", PlayMode::Once).unwrap();
        actor.queue("die", PlayMode::Loop).unwrap();
        let mut expected = Vec::new();
        for name in ["walk", "attack", "die"] {
            expected.push(PlaybackEvent::Started {
                animation: name.into(),
            });
            expected.push(PlaybackEvent::Completed {
                animation: name.into(),
                looping: name == "die",
            });
        }
        assert_queued_steps(actor, &expected);
    }

    #[test]
    fn queued_steps_ignore_the_completed_clip_period() {
        let tiny = 2.0_f32.powi(-22);
        let mut actor = scaled_clips([tiny, 1.0, 1.0], PlayMode::Once);
        actor.seek(tiny).unwrap();
        actor.queue("die", PlayMode::Loop).unwrap();
        let start = PlaybackEvent::Started {
            animation: "die".into(),
        };
        let end = PlaybackEvent::Completed {
            animation: "die".into(),
            looping: true,
        };
        assert_queued_steps(actor, &[start, end.clone(), end]);
    }

    fn playing_source(actor: &Spine) -> &Track {
        match &actor.transition.as_ref().unwrap().source {
            MixSource::Playing(track) => track,
            MixSource::Frozen(_) => panic!("expected a live source"),
        }
    }

    #[test]
    fn queued_loop_spends_the_same_distance_in_one_or_two_steps() {
        use PlaybackEvent::{Completed, Started};
        let mut actor = scaled_actor();
        actor.queue("attack", PlayMode::Loop).unwrap();
        for dt in [0.08_f32, 0.08_f32.next_down(), 0.08_f32.next_up()] {
            let mut single = actor.clone();
            let mut split = actor.clone();
            let mut expected = vec![
                Started {
                    animation: "walk".into(),
                },
                Completed {
                    animation: "walk".into(),
                    looping: true,
                },
                Started {
                    animation: "attack".into(),
                },
            ];
            if dt >= 0.08 {
                expected.push(Completed {
                    animation: "attack".into(),
                    looping: true,
                });
            }
            let mut events = split.advance(dt / 2.0);
            events.extend(split.advance(dt / 2.0));
            assert_eq!(events, expected);
            assert_eq!(single.advance(dt), expected);
            let distance = dt * 25.0;
            let tail = distance - 0.75;
            for player in [&single, &split] {
                assert_eq!(player.animation(), "attack");
                assert_eq!(player.time(), if dt == 0.08 { 0.0 } else { tail % 1.25 });
                assert_eq!(playing_source(player).time, f64::from(tail % 0.75));
            }
            assert_eq!(
                single.transition.unwrap().elapsed,
                (f64::from(dt) * f64::from(tail) / f64::from(distance)) as f32
            );
        }
    }

    #[test]
    fn once_completion_does_not_split_the_live_source_clock() {
        let mut actor = scaled_actor();
        actor.play_immediately("die", PlayMode::Loop).unwrap();
        actor.set_layer(1, "die", PlayMode::Loop, 0.5).unwrap();
        actor.play("walk", PlayMode::Once).unwrap();
        actor.advance(0.08);
        assert!(actor.is_complete());
        assert_eq!(actor.time(), 0.75);
        assert_eq!(actor.layer_time(1), Some(0.0));
        assert_eq!(playing_source(&actor).time, 0.0);
        assert_eq!(actor.transition.as_ref().unwrap().elapsed, 0.08);
    }

    #[test]
    fn queue_can_cross_multiple_boundaries_and_start_a_mix_at_the_exact_end() {
        let mut actor = scaled_actor();
        actor.queue("attack", PlayMode::Once).unwrap();
        actor.queue("die", PlayMode::Loop).unwrap();
        let mut offset = actor.clone();
        offset.seek(0.25).unwrap();
        offset.advance(0.08);
        assert_eq!((offset.animation(), offset.time()), ("die", 0.25));
        let mix = offset.transition.unwrap();
        assert_eq!(mix.elapsed, 0.01);
        assert!(matches!(mix.source, MixSource::Frozen(_)));

        let events = actor.advance(0.08);
        assert_eq!(events.len(), 5);
        assert!(
            matches!(&events[3], PlaybackEvent::Completed { animation, looping: false } if animation == "attack")
        );
        assert_eq!(actor.animation(), "die");
        assert_eq!(actor.time(), 0.0);
        assert_eq!(actor.transition.as_ref().unwrap().elapsed, 0.0);
        assert!(actor.queue.is_empty());
    }

    #[test]
    fn zero_speed_only_advances_wall_time_and_tiny_steps_survive() {
        let mut actor = scaled_actor();
        actor.play("die", PlayMode::Loop).unwrap();
        actor.queue("attack", PlayMode::Loop).unwrap();
        actor.set_speed(0.0).unwrap();
        assert!(actor.set_speed(-1.0).is_err());
        actor.advance(0.25);
        assert_eq!(actor.speed(), 0.0);
        assert_eq!(actor.time(), 0.0);
        assert_eq!(playing_source(&actor).time, 0.0);
        assert_eq!(actor.transition.as_ref().unwrap().elapsed, 0.25);
        actor.set_speed(25.0).unwrap();
        assert!(actor.advance(f32::from_bits(1)).is_empty());
        assert_eq!(actor.time(), f32::from_bits(25));
        assert_eq!(actor.queue.len(), 1);
    }

    #[test]
    fn fast_steps_match_boundary_path_bit_for_bit() {
        let mut data = fixture();
        data.animations[0].events = [0.0, 0.125, 0.125, 0.9, 1.0]
            .map(|time| AnimationEvent {
                time,
                name: "cue".into(),
                int_value: 1,
                float_value: 0.75,
                string_value: None,
                audio: None,
            })
            .to_vec();
        let rig = Arc::new(bake(&data, &BakeSettings::default()).unwrap());
        let mut fast = Spine::new(rig, "walk", PlayMode::Loop).unwrap();
        let mut ecs = fast.clone();
        let mut reference = fast.clone();
        for i in 0..600 {
            for player in [&mut fast, &mut ecs, &mut reference] {
                match i % 100 {
                    1 => player.set_speed(0.0).unwrap(),
                    3 => player.set_speed(0.73).unwrap(),
                    9 => player.set_paused(true),
                    10 => player.play("attack", PlayMode::Once).unwrap(),
                    11 => player.set_paused(false),
                    12 => player.play("walk", PlayMode::Loop).unwrap(),
                    14 => player.queue("die", PlayMode::Once).unwrap(),
                    30 => player.set_speed(2.4).unwrap(),
                    53 => player.queue("walk", PlayMode::Loop).unwrap(),
                    79 => player.seek(1.0_f32.next_down()).unwrap(),
                    _ => {}
                }
            }
            let step = match i % 100 {
                0 => 0.125,
                15 => 0.0,
                16 => f32::NAN,
                17 => -0.1,
                38 => 2.7,
                86 => 1.5,
                _ => 1.0 / 60.0,
            };
            let mut expected = Vec::new();
            if reference.paused || !step.is_finite() || step <= 0.0 {
                expected.append(&mut reference.pending);
            } else {
                reference.advance_across_keys(step, reference.advance_distance(step), |event| {
                    expected.push(event)
                });
            }
            assert_eq!(fast.advance(step), expected);
            let mut emitted = Vec::new();
            ecs.advance_with(step, |event| emitted.push(event));
            assert_eq!(emitted, expected);
            assert_eq!(ecs.time().to_bits(), reference.time().to_bits());
            assert!(ecs.track_samples().eq(reference.track_samples()));
            assert_eq!(fast.animation(), reference.animation());
            assert_eq!(fast.time().to_bits(), reference.time().to_bits());
            assert!(fast.track_samples().eq(reference.track_samples()));
            assert_eq!(fast.is_complete(), reference.is_complete());
        }
    }
}
