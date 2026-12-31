//! 播放语义快照使用动画、槽位名称，不持久化 rig、GPU 或素材句柄。
use super::*;

pub use pipit_playback::PlaybackSnapshotData as PlaybackSnapshot;

impl Spine {
    pub fn playback_snapshot(&self) -> PlaybackSnapshot {
        PlaybackSnapshot {
            animation: self.animation().into(),
            time: self.time(),
            mode: self.current.mode,
            completed: self.current.completed,
            queue: self
                .queue
                .iter()
                .map(|&(clip, mode)| (self.rig.clips[clip].name.clone(), mode))
                .collect(),
            pending: self.pending.clone(),
            speed: self.speed,
            paused: self.paused,
            skins: self.skins.clone(),
            hidden: self
                .rig
                .slots
                .iter()
                .enumerate()
                .filter(|(i, _)| self.is_hidden(*i))
                .map(|(_, slot)| slot.name.clone())
                .collect(),
            attachments: self
                .attachment_overrides
                .iter()
                .map(|(&slot, name)| (self.rig.slots[slot].name.clone(), name.clone()))
                .collect(),
        }
    }

    /// 完整预检后才替换播放状态；不重发历史释放事件，保留尚未派发的事件。
    /// 纯视觉补间与瞬时受击闪白重新建立，不改变当前轨道的业务时间。
    pub fn restore_playback(&mut self, saved: &PlaybackSnapshot) -> Result<()> {
        ensure!(saved.pending.len() <= EVENT_BUDGET, "存档待发事件超过上限");
        let mut next = Self::new(self.rig.clone(), &saved.animation, saved.mode)?;
        ensure!(
            saved.time.is_finite()
                && saved.time >= 0.0
                && saved.time <= next.rig.clips[next.current.clip].duration,
            "存档播放时间超出动画范围"
        );
        next.seek(saved.time)?;
        next.current.completed = saved.completed;
        next.set_speed(saved.speed)?;
        next.paused = saved.paused;
        next.set_skin_layers(&saved.skins.iter().map(String::as_str).collect::<Vec<_>>())?;
        for name in &saved.hidden {
            next.set_slot_hidden(name, true)?;
        }
        for (slot, attachment) in &saved.attachments {
            next.set_attachment(slot, attachment.as_deref())?;
        }
        for (animation, mode) in &saved.queue {
            next.queue(animation, *mode)?;
        }
        for event in &saved.pending {
            let animation = match event {
                PlaybackEvent::Started { animation }
                | PlaybackEvent::Completed { animation, .. }
                | PlaybackEvent::Event { animation, .. } => animation,
            };
            ensure!(
                next.rig.animation_index(animation).is_some(),
                "存档含未知动画事件"
            );
        }
        next.pending.clone_from(&saved.pending);
        next.secondary_flash_slots
            .clone_from(&self.secondary_flash_slots);
        next.tint_exempt_slots.clone_from(&self.tint_exempt_slots);
        *self = next;
        Ok(())
    }
}
