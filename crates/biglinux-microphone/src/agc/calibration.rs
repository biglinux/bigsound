//! A calibration owns the actuator for the whole pass, not the settings lock.
//! It shares the daemon's controller/ACK path; silence never causes a blind lift.
use super::session::{FrameClock, WriteResult, actuator_lock, read_owned, same_meter, write_owned};
use super::*;
use crate::pipeline::capture::VOICE_GRAPH;
use crate::services::mirror;
use crate::services::pipewire::SourceWatch;
use crate::voice_curve::Timbre;
use std::sync::atomic::{AtomicBool, Ordering};

const NO_AUDIO_TIMEOUT: Duration = Duration::from_secs(3);
/// A pass lasts seconds while somebody speaks, so it ticks at the frame rate.
const TICK: Duration = Duration::from_millis(50);
const SOURCE_POLL: Duration = Duration::from_secs(1);
/// How long a pass waits for BigSound's script to echo the entry it published.
const PUBLISHED_WITHIN: Duration = Duration::from_secs(3);
/// Why a pass whose meter or chain changed under it saves nothing; the
/// window maps these words to its own message.
const METER_CHANGED: &str = "microphone or meter changed during calibration";

/// What a pass measures through, as BigSound's script tells it.
struct Played<'a> {
    /// The microphone's key, while the script handles the microphone.
    key: Option<&'a str>,
    /// The noise filter alone plays.
    filtered: bool,
    /// It plays after the echo canceler.
    canceled: bool,
    /// The revision of the script's last text read, since the one that
    /// echoed the calibration's entry; `None` while no echo came.
    echoed: Option<u64>,
}

/// What a pass tells while it runs.
pub enum Progress {
    /// It meters from here on, on the output of the noise filter alone when
    /// `filtered` (see [`mirror::publish_for_calibration`]).
    Measuring { filtered: bool },
    /// The seconds of speech heard and the share of the pass done, from 0 to
    /// 1, each time either grows. The share never falls back and reaches 1
    /// only as the pass ends.
    Heard { voice_s: f64, done: f64 },
    /// The volume is set and stays, however the pass ends; the seconds of
    /// speech heard toward [`TIMBRE_VOICE_S`], as this starts and each time
    /// they grow.
    LearningTimbre { voice_s: f64 },
}

/// Where a pass heard the voice, and its timbre when it heard enough of one.
struct HeardVoice {
    /// The microphone's key in BigSound's script.
    microphone: String,
    canceled: bool,
    timbre: Option<Timbre>,
}

/// Retains exclusive actuator ownership until the caller has persisted the
/// outcome. Dropping this value releases the lease; no audio worker remains.
pub struct CompletedCalibration {
    pub outcome: Outcome,
    voice: HeardVoice,
    /// Held, never read: dropping it is what releases the actuator lease.
    #[expect(dead_code, reason = "RAII lease; its only job is to be dropped")]
    owner: crate::config::storage::SettingsLock,
}

impl CompletedCalibration {
    /// Keep the voice the pass heard in place of the one learned before, once
    /// its measurement is saved; whether it heard enough for a timbre.
    ///
    /// # Errors
    ///
    /// When the timbre cannot be written.
    pub fn keep_voice(&mut self) -> std::io::Result<bool> {
        if let Err(error) = voice_memory::forget(&self.voice.microphone) {
            log::error!("calibration: the voice's earlier level was not forgotten: {error}");
        }
        let Some(timbre) = self.voice.timbre.take() else {
            return Ok(false);
        };
        VoiceCurves::enroll(&self.voice.microphone, self.voice.canceled, timbre)?;
        Ok(true)
    }
}

/// One calibration pass in progress: what it is listening to, and everything it
/// has learned so far. The accumulators outlive the loop because the outcome,
/// and the decision whether to restore the entry volume, are read from them
/// after the pass ends, including when it ended in an error.
struct Pass<'a> {
    watch: &'a SourceWatch,
    source: &'a Source,
    meter: &'a Source,
    analyzer: AnalyzerConfig,
    /// Set from outside to end the pass as a failure, which restores the
    /// volume it found.
    cancel: &'a AtomicBool,
    /// Hears the pass's [`Progress`].
    report: &'a dyn Fn(Progress),
    controller: SourceController,
    clock: FrameClock,
    hop_s: f64,
    started: Instant,
    /// Frames heard as voice, counted rather than summed in seconds: sixty
    /// hops of 0.05 s add up to less than 3.
    voiced_frames: u32,
    /// The share of the pass last reported done.
    done: f64,
    speech_dbfs: Option<f64>,
    noise_dbfs: f64,
    tilt_sum: f64,
    tilt_n: u32,
    timbre: Timbre,
    /// The volume is found and no longer moves: the voice heard from here on
    /// only teaches its timbre.
    volume_set: bool,
    /// Whether the volume was ever moved. Nothing to restore if it was not.
    attempted_write: bool,
    /// The volume this pass believes it set. `None` means "unknown", which is
    /// never treated as "unchanged".
    expected: Option<f32>,
    /// When the last frame was taken; `None` until the first, since the
    /// capture stream can take seconds to be linked on a busy session.
    last_audio: Option<Instant>,
    last_poll: Instant,
    last_write: Option<Instant>,
    settled_since: Option<Instant>,
    played: Played<'a>,
}

impl<'a> Pass<'a> {
    /// Start the level monitor on `config` and the pass's clock with it.
    fn start(
        (watch, source, meter): (&'a SourceWatch, &'a Source, &'a Source),
        (cancel, report): (&'a AtomicBool, &'a dyn Fn(Progress)),
        controller: SourceController,
        config: MonitorConfig,
        entry_volume: f32,
        played: Played<'a>,
    ) -> (Self, AudioMonitor) {
        let analyzer = config.analyzer.clone();
        let hop_s = hop_seconds(&config);
        let monitor = AudioMonitor::start(config);
        let started = Instant::now();
        let pass = Pass {
            watch,
            source,
            meter,
            analyzer,
            cancel,
            report,
            controller,
            clock: FrameClock::default(),
            hop_s,
            started,
            voiced_frames: 0,
            done: 0.0,
            speech_dbfs: None,
            noise_dbfs: -120.0,
            tilt_sum: 0.0,
            tilt_n: 0,
            timbre: Timbre::default(),
            volume_set: false,
            attempted_write: false,
            expected: Some(entry_volume),
            last_audio: None,
            last_poll: started,
            last_write: None,
            settled_since: None,
            played,
        };
        (pass, monitor)
    }

    /// Listen until the pass is satisfied, times out, or something under it
    /// changes. Returns Err for every reason the measurement cannot be trusted.
    fn listen(
        &mut self,
        events: &async_channel::Receiver<Event>,
        deadline: Instant,
        hard_deadline: Instant,
    ) -> Result<(), String> {
        loop {
            let tick = Instant::now();
            self.confirm_same_meter()?;
            // Deadlines run on *all* paths, including Empty/Recovering events.
            if tick >= hard_deadline || (tick >= deadline && !self.heard_speech()) {
                if self.last_audio.is_none() {
                    return Err("the microphone sent no audio".into());
                }
                // The volume a few words reached is no level of how somebody
                // talks, and the bar promised the voice it wanted.
                if self.heard_speech() && self.voiced_s() < WANTED_VOICE_S {
                    return Err("too little speech was heard".into());
                }
                break;
            }
            if self.cancel.load(Ordering::Relaxed) {
                return Err("calibration cancelled".into());
            }
            if self.hear_more(events)? {
                break;
            }
            std::thread::sleep(TICK.saturating_sub(tick.elapsed()));
        }
        // Final readback too: a late external change is not a calibration result.
        self.confirm_same_meter()?;
        // The mirror keeps the mark until another publish: this also catches
        // an echo the script never sent, and a publish the script had not
        // told yet.
        if let Some(key) = self.played.key
            && !mirror::calibration_kept(key).map_err(|e| e.to_string())?
        {
            return Err(METER_CHANGED.into());
        }
        let (actual, muted) = read_owned(self.source, self.watch)?;
        if muted
            || self
                .expected
                .is_none_or(|volume| volume_changed(actual, volume))
        {
            self.expected = None;
            return Err("microphone changed before calibration completed".into());
        }
        Ok(())
    }

    /// Once the volume is set, go on listening until the voice's timbre is
    /// known; `None` when the person stops the pass or speaks too little.
    fn learn_timbre(
        &mut self,
        events: &async_channel::Receiver<Event>,
    ) -> Result<Option<Timbre>, String> {
        self.volume_set = true;
        // Told at once: the person may finish now without another word.
        self.report_timbre();
        let deadline = Instant::now() + TIMBRE_WITHIN;
        while self.timbre.seconds() < TIMBRE_VOICE_S {
            let tick = Instant::now();
            if tick >= deadline || self.cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            self.confirm_same_meter()?;
            self.hear_more(events)?;
            std::thread::sleep(TICK.saturating_sub(tick.elapsed()));
        }
        Ok(Some(std::mem::take(&mut self.timbre)))
    }

    fn report_timbre(&self) {
        (self.report)(Progress::LearningTimbre {
            voice_s: self.timbre.seconds(),
        });
    }

    /// Fold in what came since the last tick, unless the sound stopped or
    /// somebody moved the volume; true when the pass has heard enough.
    fn hear_more(&mut self, events: &async_channel::Receiver<Event>) -> Result<bool, String> {
        if self
            .last_audio
            .is_some_and(|at| at.elapsed() >= NO_AUDIO_TIMEOUT)
        {
            return Err("microphone audio stalled for 3 seconds".into());
        }
        self.confirm_nobody_else_moved_it()?;
        self.take_queued(events)
    }

    /// The pass meters the node it started on, which still plays the
    /// calibration's entry: another publisher of the microphone's chain,
    /// which the actuator lease does not hold off, puts its own controls
    /// back, and the script tells so.
    fn confirm_same_meter(&mut self) -> Result<(), String> {
        let entry_held = match self.played.echoed {
            Some(read) if self.watch.capturing_revision() != read => {
                let (told, revision) = self.watch.told(&self.source.node_name);
                self.played.echoed = Some(revision);
                plays_calibration(told.as_ref(), self.played.filtered)
            }
            _ => true,
        };
        if entry_held && same_meter(self.watch, self.source, self.meter) {
            return Ok(());
        }
        Err(METER_CHANGED.into())
    }

    /// A calibration owns the actuator for its whole pass. Anything that moves
    /// the volume or the mute underneath it invalidates the measurement, so the
    /// pass reads the device back on a timer and refuses to continue.
    fn confirm_nobody_else_moved_it(&mut self) -> Result<(), String> {
        if self.last_poll.elapsed() < SOURCE_POLL {
            return Ok(());
        }
        self.last_poll = Instant::now();
        let (actual, muted) = read_owned(self.source, self.watch)?;
        if muted
            || self
                .expected
                .is_none_or(|volume| volume_changed(actual, volume))
        {
            self.expected = None;
            return Err("microphone volume or mute changed outside calibration".into());
        }
        Ok(())
    }

    /// Fold every event queued since the last tick into the pass; true when
    /// the pass has heard enough. Frames arrive once per hop, as often as the
    /// loop ticks, so taking one a tick lets a late tick grow a queue whose
    /// frames all turn stale.
    fn take_queued(&mut self, events: &async_channel::Receiver<Event>) -> Result<bool, String> {
        loop {
            match events.try_recv() {
                Ok(Event::Frame(frame)) => {
                    if self.on_frame(&frame)? {
                        return Ok(true);
                    }
                }
                Ok(Event::Recovering(message)) => {
                    self.controller.interrupt();
                    self.clock.reset();
                    debug!("level: {message}");
                }
                Ok(Event::Fatal(message)) => return Err(format!("monitor failed: {message}")),
                Err(async_channel::TryRecvError::Closed) => {
                    return Err("the level monitor stopped".into());
                }
                Err(async_channel::TryRecvError::Empty) => return Ok(false),
            }
        }
    }

    /// Fold one analyzed frame into the pass. Returns true when the pass has
    /// heard enough and the level has stopped moving.
    fn on_frame(&mut self, frame: &SpectrumFrame) -> Result<bool, String> {
        let Some((dt, discontinuity)) = self.clock.take(frame, self.hop_s, Instant::now()) else {
            return Ok(false);
        };
        self.last_audio = Some(Instant::now());
        if discontinuity {
            self.controller.interrupt();
            self.settled_since = None;
        }
        let step = self
            .controller
            .observe(f64::from(frame.peak_db), dt, false, true)?;
        self.noise_dbfs = step.features.noise_dbfs;
        let trusted = step.voiced();
        if trusted {
            let volume_db = self.controller.applied_db();
            self.timbre.hear_plain(&frame.bands_db, volume_db, dt);
        }
        if self.volume_set {
            if trusted {
                self.report_timbre();
            }
            return Ok(self.timbre.seconds() >= TIMBRE_VOICE_S);
        }
        if trusted {
            // Never count missing audio as additional observed speech.
            self.voiced_frames += 1;
            self.speech_dbfs = Some(step.features.speech_dbfs);
            if let Some(tilt) = tilt_db(frame, &self.analyzer) {
                self.tilt_sum += tilt;
                self.tilt_n += 1;
            }
        }
        let wrote = self.apply(step.requested_volume)?;
        // A pause between words neither adds voice nor unsettles the level;
        // a volume short of the voice's level waits for more of it.
        let paused = step.decision.state == "voice_pause";
        if wrote || (!trusted && !paused) || step.requested_volume.is_some() || step.walking {
            self.settled_since = None;
        } else {
            self.settled_since.get_or_insert_with(Instant::now);
        }
        let settled = self.settled_since.map_or(Duration::ZERO, |at| at.elapsed());
        // The voice still wanted or the settling still due, whichever is
        // longer, weighed against the voice heard.
        let voiced_s = self.voiced_s();
        let remaining = (WANTED_VOICE_S - voiced_s)
            .max(SETTLED_FOR.saturating_sub(settled).as_secs_f64())
            .max(0.0);
        let done = voiced_s / (voiced_s + remaining);
        if trusted || done > self.done {
            self.done = self.done.max(done);
            (self.report)(Progress::Heard {
                voice_s: voiced_s,
                done: self.done,
            });
        }
        Ok(remaining == 0.0)
    }

    /// Move the volume, if the controller asked and the write interval allows.
    /// Returns whether a write actually happened.
    fn apply(&mut self, requested: Option<f32>) -> Result<bool, String> {
        let Some(requested) = requested else {
            return Ok(false);
        };
        if self
            .last_write
            .is_some_and(|at| at.elapsed() < WRITE_INTERVAL)
        {
            return Ok(false);
        }
        // An error/unknown ACK makes restoration unsafe; never guess that a
        // command which timed out did not execute.
        self.attempted_write = true;
        self.expected = None;
        let status = write_owned(
            self.source,
            self.meter,
            self.watch,
            &mut self.controller,
            requested,
        )?;
        if status != WriteResult::Applied {
            return Err("external volume/mute change interrupted calibration".into());
        }
        self.expected = Some(self.controller.applied_volume());
        self.last_write = Some(Instant::now());
        self.clock.after_write();
        Ok(true)
    }

    /// Put the entry volume back after a failed pass or one that heard nobody,
    /// and fold the restoration into the error. Ok(true) means it was restored.
    fn conclude(&self, result: Result<(), String>, entry_volume: f32) -> Result<bool, String> {
        let needs_restore = result.is_err() || !self.heard_speech();
        let restored = if needs_restore && self.attempted_write {
            restore(self.source, self.watch, entry_volume, self.expected)
        } else {
            Ok(false)
        };
        if let Err(error) = result {
            return Err(match restored {
                Ok(true) => format!("{error}; initial volume restored and verified"),
                Ok(false) => error,
                Err(restore_error) => {
                    format!("{error}; initial volume NOT restored: {restore_error}")
                }
            });
        }
        restored
    }

    fn voiced_s(&self) -> f64 {
        f64::from(self.voiced_frames) * self.hop_s
    }

    fn heard_speech(&self) -> bool {
        self.voiced_s() >= HEARD_SPEECH_S
    }

    /// What a pass that ended without an error found. Voice evidence is
    /// relative to `base_db`, the controller's gain when the pass started.
    fn outcome(
        &self,
        entry_volume: f32,
        base_db: f64,
        filtered: bool,
        volume_restored: bool,
    ) -> Outcome {
        let heard_speech = self.heard_speech();
        let voice = (heard_speech && self.tilt_n > 0)
            .then(|| {
                self.speech_dbfs.map(|level| VoiceEvidence {
                    dbfs: (level - base_db) as f32,
                    tilt_db: (self.tilt_sum / f64::from(self.tilt_n)) as f32,
                    denoised: filtered,
                })
            })
            .flatten();
        let volume = if heard_speech {
            self.controller.applied_volume()
        } else {
            entry_volume
        };
        Outcome {
            device: self.source.node_name.clone(),
            description: self.source.description.clone(),
            volume,
            speech_dbfs: self.speech_dbfs,
            noise_dbfs: self.noise_dbfs,
            heard_speech,
            volume_restored,
            voice,
        }
    }
}

/// The microphone a pass actuates, the source its level is metered from, and
/// the audible volume it found there.
fn claim_microphone(
    watch: &SourceWatch,
    microphone: Option<&str>,
) -> Result<(Source, Source, f32), String> {
    let source = watch.actuated().ok_or_else(|| match microphone {
        Some(name) => format!("{name} is no real microphone of this session"),
        None => "no unambiguous real default microphone".to_owned(),
    })?;
    let meter = watch
        .meter_source(&source)
        .ok_or("no unambiguous microphone meter")?;
    watch.wait_for_volume(&source, Duration::from_secs(1));
    let (entry_volume, muted) = read_owned(&source, watch)?;
    if muted {
        return Err("the microphone is muted".into());
    }
    if entry_volume == 0.0 {
        return Err("the microphone is at zero volume".into());
    }
    Ok((source, meter, entry_volume))
}

/// Listen for a bounded duration to the microphone whose `node.name` is
/// `microphone`, or to the default one, and keep ownership through the
/// caller's save. `cancel` set while it listens ends the pass as a failure;
/// `report` hears the pass's [`Progress`]. With `learn_timbre`, a pass that
/// set the volume goes on until it knows the voice's timbre; `cancel` set
/// from then on ends it with the volume it set.
///
/// The voice alone sets the level: for the pass the microphone plays the
/// noise filter alone (see [`mirror::publish_for_calibration`]), and its own
/// chain again after it, however the pass ends.
///
/// # Errors
///
/// [`ErrorKind::WouldBlock`](std::io::ErrorKind::WouldBlock) while another
/// pass runs, those of [`AppSettings::load_strict`], and why the pass set no
/// volume.
pub fn calibrate_held(
    seconds: f64,
    microphone: Option<&str>,
    learn_timbre: bool,
    cancel: &AtomicBool,
    report: &dyn Fn(Progress),
) -> std::io::Result<CompletedCalibration> {
    use std::io::{Error, ErrorKind};
    if !seconds.is_finite() || seconds <= 0.0 || seconds > 60.0 {
        return Err(Error::other(
            "calibration duration must be finite and in (0, 60] seconds",
        ));
    }
    let owner = actuator_lock(Duration::from_secs(4)).map_err(|e| match e.kind() {
        ErrorKind::WouldBlock => Error::new(
            ErrorKind::WouldBlock,
            "another volume adjustment is running",
        ),
        _ => e,
    })?;
    let settings = AppSettings::load_strict()?;
    let (outcome, voice) = listen(
        seconds,
        microphone,
        &settings,
        learn_timbre,
        (cancel, report),
    )
    .map_err(Error::other)?;
    Ok(CompletedCalibration {
        outcome,
        voice,
        owner,
    })
}

/// The pass of [`calibrate_held`], under its lock, on filters as `settings`
/// ask.
fn listen(
    seconds: f64,
    microphone: Option<&str>,
    settings: &AppSettings,
    learn_timbre: bool,
    (cancel, report): (&AtomicBool, &dyn Fn(Progress)),
) -> Result<(Outcome, HeardVoice), String> {
    let watch = SourceWatch::start(microphone)?;
    let (source, meter, entry_volume) = claim_microphone(&watch, microphone)?;
    let key = mirror::script_key(&source.node_name);
    let evened = plays_even_out(&watch, &source, settings)?;
    let played = match key.as_deref() {
        Some(key) => {
            mirror::publish_for_calibration(key).map_err(|e| e.to_string())?;
            let name = &source.node_name;
            match watch.wait_told(name, PUBLISHED_WITHIN, |echo| echo.calibrating) {
                Some((told, revision)) => Ok(Played {
                    key: Some(key),
                    filtered: told.graph == VOICE_GRAPH,
                    canceled: told.canceler,
                    echoed: Some(revision),
                }),
                None if !watch.is_alive() => Err("the PipeWire connection was lost".to_owned()),
                None => match mirror::calibration_kept(key) {
                    Err(e) => Err(e.to_string()),
                    Ok(false) => Err(METER_CHANGED.to_owned()),
                    // A WirePlumber started before an update runs a script
                    // that never echoes the mark; the graph it tells still
                    // holds.
                    Ok(true) => {
                        warn!("calibration: no echo of the calibrating entry, measuring as told");
                        let (told, _) = watch.told(name);
                        Ok(Played {
                            key: Some(key),
                            canceled: told.as_ref().is_some_and(|told| told.canceler),
                            filtered: told.is_some_and(|told| told.graph == VOICE_GRAPH),
                            echoed: None,
                        })
                    }
                },
            }
        }
        None => Ok(Played {
            key: None,
            filtered: false,
            canceled: false,
            echoed: None,
        }),
    };
    let measured = played.and_then(|through| {
        measure(
            seconds,
            (&watch, &source, &meter),
            entry_volume,
            (through, evened),
            learn_timbre,
            (cancel, report),
        )
    });
    if key.is_some()
        && let Err(e) = mirror::publish_mirror()
    {
        let error =
            format!("the microphone's own settings were not put back after calibration: {e}");
        // The pass is not saved, so the volume it set goes back too.
        return Err(match &measured {
            Ok((outcome, _)) if !outcome.volume_restored => {
                match restore(&source, &watch, entry_volume, Some(outcome.volume)) {
                    Ok(_) => format!("{error}; initial volume restored and verified"),
                    Err(restore) => format!("{error}; initial volume NOT restored: {restore}"),
                }
            }
            _ => error,
        });
    }
    measured
}

/// Whether the microphone's own filters, which play again after the pass, even
/// the voice out.
fn plays_even_out(
    watch: &SourceWatch,
    source: &Source,
    settings: &AppSettings,
) -> Result<bool, String> {
    let (told, _) = watch.capturing();
    let chain = mirror::voice_graph_settings(&source.node_name, settings, told.as_deref())
        .map_err(|e| e.to_string())?;
    Ok(evens_out(chain.as_ref()))
}

/// Whether `told`, what BigSound's script tells of the microphone, still
/// plays the calibration's entry through the graph the pass measures: the
/// noise filter alone when `filtered`.
fn plays_calibration(told: Option<&Capturing>, filtered: bool) -> bool {
    told.is_some_and(|entry| entry.calibrating && (entry.graph == VOICE_GRAPH) == filtered)
}

/// One pass on `source` from `entry_volume`, read on `meter` through what
/// `played` tells, for filters that even the voice out after it when `evened`;
/// it fails once that stops being so. Once the volume is set,
/// that only ends the learning of the timbre.
fn measure(
    seconds: f64,
    (watch, source, meter): (&SourceWatch, &Source, &Source),
    entry_volume: f32,
    (played, evened): (Played<'_>, bool),
    learn_timbre: bool,
    (cancel, report): (&AtomicBool, &dyn Fn(Progress)),
) -> Result<(Outcome, HeardVoice), String> {
    let filtered = played.filtered;
    let canceled = played.canceled;
    let key = played.key.unwrap_or(&source.node_name).to_owned();
    let mut controller = SourceController::for_calibration(
        entry_volume,
        f64::from(CALIBRATION_TARGET_DBFS),
        noise_ceiling_after(filtered),
    )?;
    controller.follow_even_out(evened && !canceled, false);
    let base_db = controller.applied_db();
    let config = agc_monitor_config(meter, filtered)?;
    let (mut pass, monitor) = Pass::start(
        (watch, source, meter),
        (cancel, report),
        controller,
        config,
        entry_volume,
        played,
    );
    report(Progress::Measuring { filtered });
    let events = monitor.events();
    let deadline = pass.started + Duration::from_secs_f64(seconds);
    let hard_deadline = deadline + PASS_GRACE;
    monitor.set_active(true);
    let result = pass.listen(&events, deadline, hard_deadline);
    let timbre = if learn_timbre && result.is_ok() && pass.heard_speech() {
        pass.learn_timbre(&events).unwrap_or_else(|error| {
            warn!("calibration: the voice's timbre was not learned: {error}");
            None
        })
    } else {
        None
    };
    // Synchronous teardown on success AND every error path.
    monitor.shutdown();
    let volume_restored = pass.conclude(result, entry_volume)?;
    let outcome = pass.outcome(entry_volume, base_db, filtered, volume_restored);
    let voice = HeardVoice {
        microphone: key,
        canceled,
        timbre,
    };
    Ok((outcome, voice))
}

fn restore(
    source: &Source,
    watch: &SourceWatch,
    entry: f32,
    expected: Option<f32>,
) -> Result<bool, String> {
    let expected =
        expected.ok_or("last applied volume is unknown; preserving external ownership")?;
    let (actual, muted) = read_owned(source, watch)?;
    if muted || volume_changed(actual, expected) {
        return Err("volume/mute changed outside calibration".into());
    }
    if !volume_changed(actual, entry) {
        return Ok(false);
    }
    let (actual, muted) = super::session::write_and_read(source, watch, entry)?;
    if muted || volume_changed(actual, entry) {
        return Err("restoration readback did not confirm initial volume".into());
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::{Capturing, VOICE_GRAPH, plays_calibration};
    use std::sync::atomic::AtomicBool;

    /// A pass goes on only while the script tells the calibration's mark on
    /// the graph it measures through.
    #[test]
    fn calibration_entry_still_played() {
        let told = |graph: &str, calibrating| Capturing {
            graph: graph.to_owned(),
            calibrating,
            ..Capturing::default()
        };
        let original = bigsound_core::metadata::ORIGINAL_GRAPH;
        for (entry, filtered, held) in [
            (Some(told(VOICE_GRAPH, true)), true, true),
            (Some(told(original, true)), false, true),
            (Some(told(VOICE_GRAPH, false)), true, false),
            (Some(told(original, true)), true, false),
            (Some(told(VOICE_GRAPH, true)), false, false),
            (None, true, false),
        ] {
            assert_eq!(
                plays_calibration(entry.as_ref(), filtered),
                held,
                "{entry:?} {filtered}"
            );
        }
    }

    #[test]
    fn invalid_duration_refused_before_io() {
        for seconds in [f64::NAN, f64::INFINITY, 0.0, -1.0, 61.0] {
            let refused =
                super::calibrate_held(seconds, None, false, &AtomicBool::new(false), &|_| {});
            assert!(matches!(refused, Err(error) if error.to_string().contains("duration")));
        }
    }
}
