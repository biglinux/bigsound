//! Shared control-plane safety. No audio callback acquires these locks.
use super::{
    STALE_AUDIO,
    control::{balance_changed, volume_changed},
};
use crate::{
    config,
    services::{
        audio_monitor::SpectrumFrame,
        pipewire::{Reading, Source, SourceWatch},
    },
};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// The lock every calibration and level daemon holds to write a microphone's
/// volume. Apart from the settings' own, which is never held while listening.
fn actuator_lock_file() -> PathBuf {
    config::settings_file().with_extension("agc.lock")
}

pub(super) fn actuator_lock(
    timeout: Duration,
) -> Result<config::storage::SettingsLock, std::io::Error> {
    config::storage::SettingsLock::at(&actuator_lock_file(), timeout)
}

pub(super) fn same_meter(watch: &SourceWatch, source: &Source, meter: &Source) -> bool {
    watch
        .meter_source(source)
        .is_some_and(|now| meter.same_generation(&now))
}

#[derive(Default)]
pub(super) struct FrameClock {
    last: Option<(u64, u64, Instant)>,
    discard_before: Option<Instant>,
}
impl FrameClock {
    pub(super) fn reset(&mut self) {
        self.last = None;
        self.discard_before = Some(Instant::now());
    }
    /// Discard a frame already queued before an ACK. Delivery time does not
    /// measure ADC/filter latency: step-response tests must assess that delay.
    pub(super) fn after_write(&mut self) {
        self.discard_before = Some(Instant::now());
    }
    pub(super) fn take(
        &mut self,
        frame: &SpectrumFrame,
        hop_s: f64,
        now: Instant,
    ) -> Option<(f64, bool)> {
        if frame.captured_at > now
            || now.duration_since(frame.captured_at) >= STALE_AUDIO
            || self
                .discard_before
                .is_some_and(|at| frame.captured_at <= at)
        {
            return None;
        }
        let mut discontinuity = true;
        let mut dt = hop_s;
        if let Some((epoch, seq, at)) = self.last {
            if frame.capture_epoch == epoch && frame.seq <= seq {
                return None;
            }
            if frame.capture_epoch == epoch && frame.captured_at > at {
                let audio_dt = frame.seq.saturating_sub(seq) as f64 * hop_s;
                if audio_dt <= STALE_AUDIO.as_secs_f64()
                    && frame.captured_at.duration_since(at) < STALE_AUDIO
                {
                    discontinuity = false;
                    dt = audio_dt.min(0.1);
                }
            }
        }
        self.last = Some((frame.capture_epoch, frame.seq, frame.captured_at));
        Some((dt.min(0.1), discontinuity))
    }
    pub(super) fn stale(&self) -> bool {
        self.last
            .is_some_and(|(_, _, at)| at.elapsed() >= STALE_AUDIO)
    }
}

/// Volume and mute of the actuated microphone, from the graph cache. Fails
/// when it changed generation or has not reported its `Props` yet.
pub(super) fn read_owned(source: &Source, watch: &SourceWatch) -> Result<Reading, String> {
    watch
        .reading(source)
        .ok_or_else(|| "the microphone changed or reported no volume".into())
}

/// How long a volume write may take to show in the node's `Props`.
const WRITE_READBACK: Duration = Duration::from_millis(500);

/// Write the volume, its channels' balance kept, then wait for the node to
/// report it. The microphone may still be replaced between the two.
pub(super) fn write_and_read(
    source: &Source,
    watch: &SourceWatch,
    volume: f32,
) -> Result<Reading, String> {
    let balance = watch.balance(source);
    crate::services::pipewire::set_source_volume(source, balance.as_deref(), volume)
        .map_err(|e| e.to_string())?;
    watch
        .settled_volume(source, volume, WRITE_READBACK)
        .filter(|_| watch.is_current(source))
        .ok_or_else(|| "microphone changed during the write".into())
}

/// What became of a write.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum WriteResult {
    /// It landed, and reads so.
    Applied(Reading),
    /// Another program had moved the volume, to this: nothing was written.
    External(Reading),
    /// The microphone is muted or at 0%: nothing was written.
    Muted,
}

/// Write `requested` over `expected` and `balance`, the volume and the
/// channels' balance last known in force.
pub(super) fn write_owned(
    source: &Source,
    meter: &Source,
    watch: &SourceWatch,
    (expected, balance): (f32, Option<&[f32]>),
    requested: f32,
) -> Result<WriteResult, String> {
    let before = read_owned(source, watch)?;
    if before.muted || before.volume == 0.0 {
        return Ok(WriteResult::Muted);
    }
    if volume_changed(before.volume, expected)
        || balance_changed(watch.balance(source).as_deref(), balance)
    {
        return Ok(WriteResult::External(before));
    }
    if !same_meter(watch, source, meter) {
        return Err("meter generation changed before write".into());
    }
    let after = write_and_read(source, watch, requested)?;
    if after.muted || !same_meter(watch, source, meter) {
        return Err("source muted or meter changed during write".into());
    }
    Ok(WriteResult::Applied(after))
}

/// Keep one descriptor for the daemon. Only the nonblocking flock/unlock pair
/// runs per control tick; do not create directories/open files twenty times/s.
pub(super) struct ActuatorMutex(std::fs::File);
pub(super) struct ActuatorGuard<'a>(&'a std::fs::File);
impl ActuatorMutex {
    pub(super) fn open() -> std::io::Result<Self> {
        let path = actuator_lock_file();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        big_os_kit::file_io::open_lock_file(&path).map(Self)
    }
    pub(super) fn try_acquire(&self) -> std::io::Result<Option<ActuatorGuard<'_>>> {
        match self.0.try_lock() {
            Ok(()) => Ok(Some(ActuatorGuard(&self.0))),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(error)) => Err(error),
        }
    }
}
impl Drop for ActuatorGuard<'_> {
    fn drop(&mut self) {
        if let Err(error) = self.0.unlock() {
            log::error!("AGC lock release failed: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::audio_monitor::{Analyzer, AnalyzerConfig};
    #[test]
    fn stale_frames_never_reuse_evidence() {
        let mut analyzer = Analyzer::new(AnalyzerConfig::default());
        let mut frame = analyzer.analyze_samples(&vec![0.0; 2048]);
        frame.capture_epoch = 1;
        let mut clock = FrameClock::default();
        let now = Instant::now();
        frame.captured_at = now;
        assert_eq!(clock.take(&frame, 0.05, now), Some((0.05, true)));
        assert_eq!(clock.take(&frame, 0.05, now), None);
        frame.capture_epoch = 2;
        frame.seq = 0;
        frame.captured_at = now + Duration::from_millis(50);
        assert_eq!(
            clock.take(&frame, 0.05, frame.captured_at),
            Some((0.05, true))
        );
        frame.seq = 1;
        assert_eq!(
            clock.take(&frame, 0.05, frame.captured_at + STALE_AUDIO),
            None
        );
        clock.after_write();
        frame.captured_at = clock.discard_before.unwrap();
        assert_eq!(clock.take(&frame, 0.05, frame.captured_at), None);
    }
    /// A muted microphone, one the person moved and one whose meter changed
    /// generation are left alone: no write runs. A node id no graph has keeps
    /// one that does run away from the session's microphones.
    #[test]
    fn volume_not_ours_left_alone() {
        let microphone = Source {
            node_id: u32::MAX,
            object_serial: Some("7".into()),
            core_cookie: Some(1),
            node_name: "alsa_input.test".into(),
            description: "test".into(),
        };
        let stale_meter = Source {
            object_serial: Some("6".into()),
            ..microphone.clone()
        };
        let muted_or_silent = |written: &_| matches!(written, Ok(WriteResult::Muted));
        let external =
            |written: &_| matches!(written, Ok(WriteResult::External(now)) if now.volume == 0.7);
        let refused = |written: &Result<WriteResult, String>| {
            written.as_ref().err().map(String::as_str)
                == Some("meter generation changed before write")
        };
        type Expected<'a> = &'a dyn Fn(&Result<WriteResult, String>) -> bool;
        let cases: [(f32, bool, &Source, Expected<'_>); 4] = [
            (1.0, true, &microphone, &muted_or_silent),
            (0.0, false, &microphone, &muted_or_silent),
            (0.7, false, &microphone, &external),
            (1.0, false, &stale_meter, &refused),
        ];
        for (volume, muted, meter, expected) in cases {
            let watch = SourceWatch::of_microphone(&microphone, volume, muted);
            let written = write_owned(&microphone, meter, &watch, (1.0, None), 1.2);
            assert!(expected(&written), "{written:?} at {volume}, muted {muted}");
        }
        let watch = SourceWatch::of_microphone(&microphone, 1.0, false);
        let left_lower = Some([0.5, 1.0].as_slice());
        let written = write_owned(&microphone, &microphone, &watch, (1.0, left_lower), 1.2);
        assert!(
            matches!(written, Ok(WriteResult::External(_))),
            "{written:?}"
        );
    }
}
