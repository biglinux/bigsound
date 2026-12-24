//! Capture level: short calibration passes, and a daemon that needs none.
//!
//! Two jobs, one loop, because both do the same thing: meter the raw source that
//! is being actuated, normalize every observation before it becomes history, and
//! drive the capture volume through `wpctl` with a readback for every write.
//!
//! What they do not share is authority. A pass runs for a few seconds while the
//! person is speaking into their microphone on purpose, so it may move the
//! volume anywhere. The daemon runs all day next to televisions, other people and
//! open windows, so it learns the level of the voice nearest the microphone and
//! lets no quieter voice raise the volume (see `voice_level`), inside the limits
//! somebody drew, where they drew any.

mod calibration;
mod control;
mod features;
mod session;
mod voice_level;
pub(crate) mod voice_memory;
pub use calibration::{CompletedCalibration, Progress, calibrate_held};

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{PoisonError, mpsc};
use std::time::{Duration, Instant};

use log::{debug, error, info, warn};

use crate::config::{
    AppSettings, CALIBRATION_TARGET_DBFS, CompressorConfig, DeviceCalibration, MicrophoneChain,
    NoiseModel, VOICE_LEVEL_MARGIN_DB, VoiceEvidence, VoiceProfile,
};
#[cfg(test)]
use crate::gain_policy::GainPolicy;
use crate::gain_policy::NOISE_MARGIN_DB;
use crate::pipeline::capture::even_undo;
use crate::services::audio_monitor::{
    AnalyzerConfig, AudioMonitor, Event, MonitorConfig, SpectrumFrame, band_range_hz,
};
use crate::services::pipewire::Source;
use bigsound_core::metadata::Capturing;

use crate::voice_curve::{Applied, VoiceCurves};
use control::{SourceController, volume_changed};
pub(crate) use features::FeatureExtractor;
use voice_level::Speaker;

/// How often the daemon checks whether a calibration pass has released the
/// capture volume. Only while a pass holds it; otherwise nothing wakes the
/// daemon but the graph, the settings file and its own audio frames.
const CALIBRATION_CHECK: Duration = Duration::from_millis(250);
const STALE_AUDIO: Duration = Duration::from_millis(250);
/// Grace period before an idle microphone releases the capture. Short application
/// relinks (a call app switching devices, a page reload) must not cost a teardown
/// and a respawn, but an actually idle mic has to reach the point where the USB
/// device can suspend. Holding the meter open costs about 331 wakeups/s
/// and keeps the ALSA node out of `S` for as long as it lives.
const DEMAND_GRACE: Duration = Duration::from_secs(2);
// Keep 20 Hz decisions, but coalesce expensive CLI write/readback transactions.
// Pending rate-limited steps accumulate; this is not a second gain controller.
const WRITE_INTERVAL: Duration = Duration::from_millis(200);
/// How long a failed volume write rests before the daemon reads the volume
/// again and goes on from it: a busy session answers late.
const WRITE_RETRY: Duration = Duration::from_secs(5);
/// The most PipeWire makes up for a hardware mixer whose steps are coarse. A
/// larger software volume is one the mixer does not have.
const MIXER_STEP_DB: f32 = 3.0;
/// A pass ends early once the volume has stopped moving for this long. Nobody
/// should stand there talking at a finished job.
const SETTLED_FOR: Duration = Duration::from_millis(1500);
/// However settled it looks, a pass hears this much speech before it may end:
/// a volume that never had to move is "settled" from the first tick, and one
/// syllable with the room behind it is no measurement of how somebody talks.
/// The window shows it filling as the person speaks.
pub const WANTED_VOICE_S: f64 = 3.0;
/// Speech a pass learns the timbre of the voice from, what it heard while it
/// set the volume included.
pub const TIMBRE_VOICE_S: f64 = crate::voice_curve::RECOGNIZED_AFTER_S;
/// How long a pass that set the volume waits for that speech.
const TIMBRE_WITHIN: Duration = Duration::from_secs(60);
/// Voiced audio a pass needs before it believes somebody spoke to it. Half a
/// second of real speech; a door closing is shorter, and a whole pass of nothing
/// never reaches it.
const HEARD_SPEECH_S: f64 = 0.5;
/// A pass that is still climbing when its time runs out gets this much longer.
/// A microphone that has to travel from 30% to 300% is doing exactly what it was
/// asked to do, and cutting it off there is how a working pass came back as
/// "I did not hear you".
const PASS_GRACE: Duration = Duration::from_secs(12);

/// What one calibration pass found. `volume` is the `wpctl` fraction it settled
/// on; `heard_speech` is false when the person never spoke, which is the one
/// outcome a caller must not save.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Outcome {
    pub device: String,
    pub description: String,
    pub volume: f32,
    pub speech_dbfs: Option<f64>,
    pub noise_dbfs: f64,
    pub heard_speech: bool,
    /// True when the pass put the microphone back where it found it, because it
    /// never heard anybody and has no business changing anything.
    pub volume_restored: bool,
    /// Spectral/level evidence for the daemon's conservative heuristic
    /// later (not speaker identification). Absent when nobody spoke, since then nothing was observed.
    #[serde(skip)]
    pub voice: Option<VoiceEvidence>,
}

/// Split of the legacy spectral-shape index. The statistic is a difference of
/// mean logarithmic band magnitudes, not a ratio of integrated band energies.
/// Distance, reverberation, microphone direction and EQ can all change it.
/// It cannot establish identity or reliably distinguish TV from a nearby voice.
const TILT_SPLIT_HZ: f64 = 2000.0;

/// Preserve the persisted index definition; changing to energy requires an
/// explicit calibration format migration, not silently reusing old thresholds.
fn tilt_db(frame: &SpectrumFrame, config: &AnalyzerConfig) -> Option<f64> {
    let (mut low, mut low_n, mut high, mut high_n) = (0.0_f64, 0_u32, 0.0_f64, 0_u32);
    for (index, band) in frame.bands_db.iter().enumerate() {
        let Some((start, _end)) = band_range_hz(config, index) else {
            continue;
        };
        let value = f64::from(*band);
        if !value.is_finite() {
            continue;
        }
        if start >= TILT_SPLIT_HZ {
            high += value;
            high_n += 1;
        } else {
            low += value;
            low_n += 1;
        }
    }
    (low_n > 0 && high_n > 0).then(|| high / f64::from(high_n) - low / f64::from(low_n))
}

/// The raw floor this controller measures is what the microphone's own converter
/// produces, not what the chain delivers: with noise reduction on, that hiss is
/// gone by the time anybody hears it. Vetoing a boost over it blocks every mic
/// whose converter is noisy: most built-in and webcam microphones. `chain`
/// holds the settings the voice graph the meter hears plays, `None` for the
/// raw device.
fn noise_ceiling(chain: Option<&AppSettings>) -> Option<f64> {
    noise_ceiling_after(filters_noise(chain))
}

/// Whether the voice graph of `chain` runs the noise filter.
fn filters_noise(chain: Option<&AppSettings>) -> bool {
    chain.is_some_and(|played| played.noise_reduction.enabled)
}

/// Whether the meter takes the noise out by itself: the voice is judged alone
/// also where the microphone plays without the noise filter, `filtered` off.
fn meter_denoises(filtered: bool) -> bool {
    !filtered && NoiseModel::Dfn3.plugin_available()
}

/// The noise ceiling of a meter that hears the noise filter's output when
/// `filtered`: only a voice heard through its noise needs one.
fn noise_ceiling_after(filtered: bool) -> Option<f64> {
    // A margin under the level we are aiming for, not a fixed dBFS.
    (!filtered && !meter_denoises(filtered))
        .then(|| f64::from(CALIBRATION_TARGET_DBFS) - NOISE_MARGIN_DB)
}

/// Analyze at the same 20 Hz cadence as the controller instead of computing
/// 93.75 spectra/s and discarding most of them. All 2400 new samples still
/// contribute to peak/RMS safety, even though the FFT window remains 2048.
fn agc_monitor_config(meter: &Source, filtered: bool) -> Result<MonitorConfig, String> {
    Ok(MonitorConfig {
        hop_size: 2400,
        hop_levels: true,
        latency_ms: 50,
        denoise: meter_denoises(filtered),
        target: meter
            .object_serial
            .clone()
            .ok_or("meter serial unavailable")?,
        ..MonitorConfig::default()
    })
}

/// The audio one analyzed frame of `config` advances, in seconds.
fn hop_seconds(config: &MonitorConfig) -> f64 {
    config.hop_size as f64 / f64::from(config.analyzer.sample_rate)
}

/// The controller settings a pass runs with: a correction bound wide enough to
/// carry a weak microphone the whole way to 300%, and a boost extreme that gets
/// it there while somebody is still talking.
#[cfg(test)]
fn pass_config(base_db: f64, noise_ceiling_dbfs: Option<f64>) -> crate::gain_policy::Config {
    crate::gain_policy::Config {
        target_speech_dbfs: f64::from(CALIBRATION_TARGET_DBFS),
        noise_ceiling_dbfs,
        max_boost_db: (control::MAX_VOL_DB - base_db).max(0.0),
        min_digital_db: (control::MIN_VOL_DB - base_db).min(0.0),
        rise_ceil_db_per_s: 8.0,
        track_release_s: 0.0,
        ..crate::gain_policy::Config::default()
    }
}

/// What wakes the daemon. It sleeps until one of these arrives.
enum Wake {
    /// The graph cache changed: a node, a link, the default or a volume.
    Graph,
    /// A new `settings.json` or `microphone-chains.json` was written.
    Settings,
    /// An event from the audio monitor of the given generation.
    Audio(u64, Event),
    /// That monitor's channel closed.
    AudioClosed(u64),
}

/// The daemon that levels the microphone in use while a program records.
pub fn run() -> std::process::ExitCode {
    info!("level: daemon started");
    let (wake, wakes) = mpsc::channel();
    let followed = [
        crate::config::settings_file(),
        bigsound_core::state_files::microphone_chains_path(),
    ];
    if let Err(error) = watch_settings(wake.clone(), &followed) {
        error!("level: cannot follow the settings files: {error}");
        return std::process::ExitCode::FAILURE;
    }
    let mut reported = String::new();
    // One connection for the daemon's life, replaced only when it dies: see
    // `SourceWatch::connect` for what reconnecting on every retry did.
    let mut watch: Option<crate::services::pipewire::SourceWatch> = None;
    loop {
        if !watch
            .as_ref()
            .is_some_and(crate::services::pipewire::SourceWatch::is_alive)
        {
            watch = None;
            let graph = wake.clone();
            match crate::services::pipewire::SourceWatch::connect(move || {
                let _ = graph.send(Wake::Graph);
            }) {
                Ok(connected) => watch = Some(connected),
                Err(error) => {
                    if error != reported {
                        warn!("level: session ended: {error}; retrying");
                        reported = error;
                    }
                    std::thread::sleep(Duration::from_secs(2));
                    continue;
                }
            }
        }
        let Some(current) = watch.as_ref() else {
            continue;
        };
        match drive(current, &wake, &wakes) {
            Ok(()) => reported.clear(),
            Err(error) => {
                if error != reported {
                    warn!("level: session ended: {error}; retrying");
                    reported = error;
                }
                // A metering error is never consent to change an ALSA card profile.
                // Explicit recovery in the UI remains available. What resolves it
                // (a microphone appearing, a new default) arrives as a change.
                let _ = wakes.recv();
            }
        }
    }
}

/// Wake the daemon whenever one of `files` is replaced or removed:
/// `settings.json` and BigSound's `microphone-chains.json`, each microphone's
/// own chain. Both are written atomically, so a write closing in their
/// directory or a rename into it is the event to follow. A directory that is
/// missing, removed or renamed aside is followed again once its parent
/// reports it made; the daemon makes none, which would take the place of one
/// being moved in. The watch ends at the first event after the daemon is
/// gone.
fn watch_settings(
    wake: mpsc::Sender<Wake>,
    files: &[std::path::PathBuf],
) -> std::io::Result<std::thread::JoinHandle<()>> {
    use std::ffi::{CStr, CString};
    use std::io::Read;
    use std::os::fd::FromRawFd;
    use std::os::unix::ffi::OsStrExt;

    const FOLDER_EVENTS: u32 = libc::IN_CLOSE_WRITE
        | libc::IN_MOVED_TO
        | libc::IN_DELETE
        | libc::IN_MOVED_FROM
        | libc::IN_MOVE_SELF
        | libc::IN_ONLYDIR;
    const PARENT_EVENTS: u32 = libc::IN_CREATE | libc::IN_MOVED_TO | libc::IN_ONLYDIR;

    // SAFETY: inotify_init1 takes only flags; a non-negative result is a new
    // descriptor this function owns.
    let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `fd` was just opened and is owned by nothing else.
    let mut events = unsafe { std::fs::File::from_raw_fd(fd) };
    let add_watch = move |path: &CStr, mask: u32| {
        // SAFETY: `fd` is a live inotify descriptor for the thread's life,
        // which `events` owns, and `path` a NUL-terminated path.
        let descriptor = unsafe { libc::inotify_add_watch(fd, path.as_ptr(), mask) };
        if descriptor < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(descriptor)
    };
    // The watch descriptor of directory `dir`, or -1 while it is missing or
    // no directory, until its parent reports it made; any other refusal is
    // logged.
    let follow_dir = move |dir: &CStr| match add_watch(dir, FOLDER_EVENTS) {
        Ok(descriptor) => descriptor,
        Err(error) => {
            if !matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR)) {
                warn!("level: cannot follow {}: {error}", dir.to_string_lossy());
            }
            -1
        }
    };
    // Watch `target`'s directory as it is now, dropping the watch of the one
    // it replaced; true when that gave the directory a new watch.
    let refollow = move |target: &mut Followed| {
        let descriptor = follow_dir(&target.dir);
        if descriptor == target.descriptor {
            return false;
        }
        if target.descriptor >= 0 {
            // SAFETY: `fd` is live while `events` is, and the descriptor is
            // one of its watches or one the kernel already dropped.
            unsafe { libc::inotify_rm_watch(fd, target.descriptor) };
        }
        target.descriptor = descriptor;
        descriptor >= 0
    };
    let mut followed = Vec::new();
    for path in files {
        let Some((dir, parent, dir_name, name)) = path
            .parent()
            .and_then(|dir| Some((dir, dir.parent()?, dir.file_name()?, path.file_name()?)))
        else {
            return Err(std::io::Error::other(format!(
                "{} is not in a folder with a parent",
                path.display()
            )));
        };
        // The parent first, so a directory made before its own watch is
        // reported.
        let parent = match add_watch(&CString::new(parent.as_os_str().as_bytes())?, PARENT_EVENTS) {
            Ok(descriptor) => descriptor,
            Err(error) => {
                warn!(
                    "level: cannot follow the folders made in {}: {error}",
                    parent.display()
                );
                -1
            }
        };
        let dir = CString::new(dir.as_os_str().as_bytes())?;
        let descriptor = follow_dir(&dir);
        followed.push(Followed {
            dir,
            dir_name: dir_name.as_bytes().to_vec(),
            name: name.as_bytes().to_vec(),
            descriptor,
            parent,
        });
    }
    let watcher = std::thread::Builder::new()
        .name("agc-settings-watch".into())
        .spawn(move || {
            // Room for several events; each is a 16-byte header and its name.
            let mut buffer = [0_u8; 4096];
            while let Ok(read) = events.read(&mut buffer) {
                let mut changed = false;
                for (descriptor, mask, name) in events_in(&buffer[..read]) {
                    // Events were lost: follow each directory as it is now.
                    if mask & libc::IN_Q_OVERFLOW != 0 {
                        for target in &mut followed {
                            refollow(target);
                        }
                        changed = true;
                        continue;
                    }
                    for target in &mut followed {
                        changed |= target.changed_by(descriptor, mask, name, refollow);
                    }
                }
                if changed && wake.send(Wake::Settings).is_err() {
                    return;
                }
            }
        })?;
    Ok(watcher)
}

/// One file followed through the watch on its directory, and the
/// directory through the watch on its parent; a negative descriptor is
/// no watch.
struct Followed {
    dir: std::ffi::CString,
    dir_name: Vec<u8>,
    name: Vec<u8>,
    descriptor: i32,
    parent: i32,
}

impl Followed {
    /// Whether the event `mask` on `name`, which the watch `descriptor`
    /// reports, may have changed the file; `refollow` watches its directory
    /// again once it was replaced.
    fn changed_by(
        &mut self,
        descriptor: i32,
        mask: u32,
        name: &[u8],
        refollow: impl Fn(&mut Self) -> bool,
    ) -> bool {
        if descriptor == self.descriptor {
            // The directory went, and its file with it.
            if mask & (libc::IN_IGNORED | libc::IN_MOVE_SELF) != 0 {
                refollow(self);
                return true;
            }
            return name == self.name;
        }
        // A directory removed while something holds it open reports no
        // IN_IGNORED until it is closed.
        descriptor == self.parent && name == self.dir_name && refollow(self)
    }
}

/// The watch descriptor, mask and file name of each `struct inotify_event`
/// record in a buffer.
fn events_in(buffer: &[u8]) -> impl Iterator<Item = (i32, u32, &[u8])> {
    let mut rest = buffer;
    std::iter::from_fn(move || {
        let header = rest.get(..16)?;
        let descriptor = i32::from_ne_bytes(header[..4].try_into().ok()?);
        let mask = u32::from_ne_bytes(header[4..8].try_into().ok()?);
        let len = u32::from_ne_bytes(header[12..16].try_into().ok()?) as usize;
        let name = rest.get(16..16 + len)?;
        rest = &rest[16 + len..];
        Some((
            descriptor,
            mask,
            name.split(|byte| *byte == 0).next().unwrap_or_default(),
        ))
    })
}

fn calibration_for(settings: &AppSettings, device: &str) -> Option<DeviceCalibration> {
    settings.mic_calibration.devices.get(device).copied()
}

/// The running daemon: what it is metering, and everything it must remember
/// between frames. One loop drives it; each concern below is one step of that
/// loop, so the order they run in is visible in `run` rather than buried.
struct Daemon<'a> {
    watch: &'a crate::services::pipewire::SourceWatch,
    source: &'a Source,
    meter: &'a Source,
    config: MonitorConfig,
    monitor: AudioMonitor,
    /// Its own for every monitor, so a late event of a replaced one is dropped.
    monitor_generation: u64,
    wake: mpsc::Sender<Wake>,
    controller: SourceController,
    clock: session::FrameClock,
    /// What the voice may look like inside limits somebody drew; without
    /// them, the level learned tells the person's voice from the others.
    voice_profile: Option<VoiceProfile>,
    /// The voice a calibration measured, as the meter hears it.
    measured: Option<VoiceProfile>,
    /// The microphone's key in BigSound's script, which names its input port.
    key: String,
    /// The settings of the voice graph the meter hears.
    chain: Option<AppSettings>,
    /// The curves learned from the voice on this microphone.
    curves: VoiceCurves,
    /// The meter hears the voice after the echo canceler.
    canceled: bool,
    /// The compressor of `chain` the meter undoes; `None` while it hears the
    /// sound as recorded.
    undone: Option<CompressorConfig>,
    /// PipeWire applies the whole volume: the microphone has none.
    software_only: bool,
    /// Whether the microphone's card says it has a volume; `None` while
    /// nothing tells.
    hardware_volume: Option<bool>,
    /// What the equalizer of `chain` adds.
    applied: Applied,
    /// The curve changed and no publish has taken it yet.
    curve_owed: bool,
    /// The revision of `capturing` the bounds were last read at. The script
    /// tells the voice graph after the files that ask for it are written, so
    /// a new revision reads them again.
    capturing_revision: u64,
    muted: bool,
    metering: bool,
    idle_since: Option<Instant>,
    last_audio: Instant,
    last_log: Instant,
    last_write: Option<Instant>,
    /// When to go on after a failed write.
    recover_at: Option<Instant>,
    restart_at: Option<Instant>,
    readback_ok: bool,
    paused_for_calibration: bool,
    /// Enforce an explicit range once, not once per idle poll: later manual
    /// changes must not be repeatedly clamped back by a silent microphone.
    enforce_range: bool,
}

impl Daemon<'_> {
    fn run(
        &mut self,
        mutex: &session::ActuatorMutex,
        wakes: &mpsc::Receiver<Wake>,
    ) -> Result<(), String> {
        // The first pass runs at once: a consumer may already be recording.
        let mut first = true;
        loop {
            let wake = if std::mem::take(&mut first) {
                None
            } else {
                self.next_wake(wakes)?
            };
            let Some(owner) = mutex.try_acquire().map_err(|e| e.to_string())? else {
                self.yield_to_calibration();
                continue;
            };
            if !session::same_meter(self.watch, self.source, self.meter) {
                return Ok(());
            }
            let resuming = self.paused_for_calibration;
            let retold = matches!(wake, Some(Wake::Graph))
                && self.watch.capturing_revision() != self.capturing_revision;
            if (resuming || retold || matches!(wake, Some(Wake::Settings)))
                && !self.reload_settings()?
            {
                return Ok(()); // another way to drive this microphone, or none
            }
            self.resume_from_calibration()?;
            self.follow_demand();
            self.enforce_range()?;
            if self.metering {
                self.follow_meter(wake)?;
            }
            drop(owner);
        }
    }

    /// Wait for the next wake, or `None` once [`Self::deadline`] passed first.
    fn next_wake(&self, wakes: &mpsc::Receiver<Wake>) -> Result<Option<Wake>, String> {
        let Some(deadline) = self.deadline() else {
            return Ok(Some(wakes.recv().map_err(|_| "wake-up channel closed")?));
        };
        match wakes.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(wake) => Ok(Some(wake)),
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err("wake-up channel closed".into()),
        }
    }

    /// Act on what the graph and the current monitor reported while metering,
    /// and restart a monitor that went quiet.
    fn follow_meter(&mut self, wake: Option<Wake>) -> Result<(), String> {
        if matches!(wake, Some(Wake::Graph)) {
            self.read_source()?;
        }
        if !self.restart_monitor_if_due() {
            return Ok(());
        }
        match wake {
            Some(Wake::Audio(generation, event)) if generation == self.monitor_generation => {
                self.handle_event(event)?;
            }
            Some(Wake::AudioClosed(generation)) if generation == self.monitor_generation => {
                self.schedule_restart();
            }
            _ => {
                if self.clock.stale() {
                    self.controller.interrupt();
                    self.clock.reset();
                }
            }
        }
        if self.last_audio.elapsed() >= Duration::from_secs(3) && self.restart_at.is_none() {
            self.schedule_restart();
        }
        Ok(())
    }

    /// When the loop must wake even if nothing arrives: a calibration that may
    /// end, a grace period that may run out, a monitor to restart, audio that
    /// may have stopped. `None` while idle, so the daemon sleeps on events.
    fn deadline(&self) -> Option<Instant> {
        let now = Instant::now();
        if self.paused_for_calibration {
            return Some(now + CALIBRATION_CHECK);
        }
        if !self.metering {
            return None;
        }
        if let Some(at) = self.restart_at {
            return Some(at);
        }
        Some(
            self.idle_since
                .map_or(now + STALE_AUDIO, |since| since + DEMAND_GRACE),
        )
    }

    /// Start the monitor's bridge into the wake-up channel. It ends when the
    /// monitor's channel closes, after reporting that it did.
    fn bridge_monitor(&mut self) {
        // The channel outlives a session, and so do the events left in it.
        static STARTED: AtomicU64 = AtomicU64::new(1);
        self.monitor_generation = STARTED.fetch_add(1, Ordering::Relaxed);
        let generation = self.monitor_generation;
        let events = self.monitor.events();
        let wake = self.wake.clone();
        let _ = std::thread::Builder::new()
            .name("agc-monitor-events".into())
            .spawn(move || {
                while let Ok(event) = events.recv_blocking() {
                    if wake.send(Wake::Audio(generation, event)).is_err() {
                        return;
                    }
                }
                let _ = wake.send(Wake::AudioClosed(generation));
            });
    }

    /// A calibration pass owns the actuator. Stand down completely while it
    /// does, and do not re-enforce the range on the way back in.
    fn yield_to_calibration(&mut self) {
        if self.paused_for_calibration {
            return;
        }
        // The pass may write what it hears over these, never the reverse.
        self.keep_level();
        self.keep_curves();
        self.monitor.set_active(false);
        self.controller.interrupt();
        self.clock.reset();
        self.metering = false;
        self.paused_for_calibration = true;
        self.enforce_range = false;
    }

    /// Re-read the settings when the file changes, and after a calibration.
    /// Returns false when the microphone is no longer followed, gained or
    /// lost its limits or its noise filter, or listens to another port:
    /// [`drive`] starts over.
    fn reload_settings(&mut self) -> Result<bool, String> {
        let settings = AppSettings::load_strict().map_err(|e| e.to_string())?;
        let name = &self.source.node_name;
        let window = calibration_for(&settings, name).and_then(|d| d.window());
        let (told, revision) = self.watch.capturing();
        let old = self.controller.window();
        if !settings.mic_calibration.follows(name)
            || window.is_some() != old.is_some()
            || microphone_key(name, told.as_deref()) != self.key
        {
            return Ok(false);
        }
        if let Some((low, high)) = window {
            if !self.controller.set_window(low, high) {
                return Err("invalid live gain window".into());
            }
            self.enforce_range |= self.controller.window() != old;
        }
        let chain = crate::services::mirror::voice_graph_settings(name, &settings, told.as_deref())
            .map_err(|e| e.to_string())?;
        if meter_denoises(filters_noise(chain.as_ref())) != self.config.denoise {
            return Ok(false);
        }
        self.capturing_revision = revision;
        self.measured = voice_profile(&settings, name, chain.as_ref());
        self.voice_profile = window.and(self.measured);
        self.controller
            .set_noise_ceiling(noise_ceiling(chain.as_ref()));
        if !same_filters(chain.as_ref(), self.chain.as_ref()) {
            self.controller.filters_changed();
        }
        self.canceled = after_canceler(name, told.as_deref());
        self.hardware_volume = hardware_volume(name, told.as_deref());
        self.applied = Applied::of(chain.as_ref(), &self.config.analyzer);
        self.chain = chain;
        self.undo_evening();
        Ok(true)
    }

    /// Judge the voice before Even out, which hides how far it is from the
    /// target, and keep the volume from undoing what Even out plays: PipeWire
    /// applies its part of a microphone's volume after the filters, except
    /// where they run in the echo canceler.
    fn undo_evening(&mut self) {
        let reading = self
            .watch
            .volume_and_mute(self.source)
            .zip(self.watch.software_volume(self.source))
            .filter(|_| !self.canceled);
        let software = reading.map_or(1.0, |(_, software)| software);
        self.software_only = self.hardware_volume.map_or_else(
            || {
                self.software_only
                    || reading.is_some_and(|((volume, _), software)| {
                        no_volume_of_its_own(volume, software)
                    })
            },
            |own| !own,
        );
        self.controller.follow_even_out(
            !self.canceled && evens_out(self.chain.as_ref()),
            self.software_only,
        );
        let before = (20.0 * software.log10()).abs() <= MIXER_STEP_DB;
        let wanted = self
            .chain
            .as_ref()
            .map(|chain| chain.compressor)
            .filter(|compressor| before && compressor.enabled);
        let name = &self.source.node_name;
        let mut undo = self
            .config
            .compression
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if wanted != self.undone {
            self.undone = wanted;
            *undo = wanted.and_then(|compressor| {
                even_undo(compressor, self.config.analyzer.sample_rate, name)
            });
        }
        if let Some(undo) = undo.as_mut() {
            undo.undo.set_later_volume(software);
        }
    }

    /// Keep the level of a voice heard. Once metering stopped it is kept
    /// already: a pass may have measured another since, or the person deleted
    /// the file.
    fn keep_level(&self) {
        if self.metering
            && let Some(level) = self.controller.heard_voice()
        {
            voice_memory::keep(&self.key, level);
        }
    }

    /// Keep the curves of a voice heard, as [`Self::keep_level`] does its
    /// level, unless the person deleted the file.
    fn keep_curves(&mut self) {
        if self.curves.forget_deleted() {
            self.curve_owed = true;
        } else if self.metering && self.controller.heard_voice().is_some() {
            self.curves.keep(&self.key);
        }
    }

    /// Keep the voice heard for this microphone's next capture, which plays
    /// the curve learned.
    fn keep_voice(&mut self) {
        // The tone of a recording never changes within it.
        if self.metering && !self.watch.has_consumer() && self.controller.heard_voice().is_some() {
            self.curve_owed |= self.curves.settle();
        }
        self.keep_level();
        self.keep_curves();
        if !self.curve_owed {
            return;
        }
        match crate::services::mirror::publish_mirror() {
            Ok(()) => {
                self.curve_owed = false;
                // The chain the meter hears changed with it.
                let _ = self.wake.send(Wake::Settings);
            }
            Err(error) => warn!("level: the curve learned waits: {error}"),
        }
    }

    /// Whatever the calibration left behind is the new truth: adopt the volume
    /// it set instead of assuming the one this loop last wrote.
    fn resume_from_calibration(&mut self) -> Result<(), String> {
        if !self.paused_for_calibration {
            return Ok(());
        }
        let (actual, is_muted) = session::read_owned(self.source, self.watch)?;
        self.controller.adopt_calibrated_volume(actual)?;
        if let Some(level) = known_level(&self.key, self.measured) {
            self.controller.remember_voice(level);
        }
        self.muted = is_muted;
        self.paused_for_calibration = false;
        self.readback_ok = true;
        self.clock.reset();
        self.last_audio = Instant::now();
        Ok(())
    }

    /// Meter only while somebody is actually listening to the microphone, and
    /// stop a grace period after the last consumer goes away.
    fn follow_demand(&mut self) {
        if self.watch.has_consumer() {
            self.idle_since = None;
            if !self.metering {
                self.metering = true;
                // A pass, or a person deleting the file, changed it meanwhile.
                self.curve_owed |= self.curves.forget_deleted();
                self.curves = VoiceCurves::recall(&self.key);
                self.monitor.set_active(true);
                self.clock.reset();
                self.last_audio = Instant::now();
                // Resuming after idle requires a fresh volume/mute reading.
                self.readback_ok = false;
                if let Err(error) = self.read_source() {
                    debug!("level: {error}");
                }
                self.controller.begin_capture();
            }
        } else if self.idle_since.get_or_insert_with(Instant::now).elapsed() >= DEMAND_GRACE
            && self.metering
        {
            self.monitor.set_active(false);
            self.keep_voice();
            self.metering = false;
            self.controller.interrupt();
            self.clock.reset();
        }
    }

    /// Pull a volume left outside the calibrated range back into it, once per
    /// range change. A failure here is the actuator's, not the policy's.
    fn enforce_range(&mut self) -> Result<(), String> {
        if !self.enforce_range {
            return Ok(());
        }
        self.enforce_range = false;
        let Some((low, high)) = self.controller.licensed() else {
            return Ok(());
        };
        let (actual, is_muted) = session::read_owned(self.source, self.watch)?;
        if is_muted
            || actual <= 0.0
            || volume_changed(actual, self.controller.applied_volume())
            || (low..=high).contains(&actual)
        {
            return Ok(());
        }
        match session::write_owned(
            self.source,
            self.meter,
            self.watch,
            &mut self.controller,
            actual.clamp(low, high),
        ) {
            Ok(_) => {
                self.clock.after_write();
                self.last_write = Some(Instant::now());
            }
            Err(error) => {
                self.write_failed();
                warn!("level: range enforcement failed: {error}");
            }
        }
        Ok(())
    }

    /// Read volume and mute back whenever the graph reports a change: anything
    /// that moved them behind this loop's back invalidates the evidence it has
    /// accumulated.
    fn read_source(&mut self) -> Result<(), String> {
        match session::read_owned(self.source, self.watch) {
            Ok((actual, is_muted)) => {
                self.readback_ok = true;
                self.undo_evening();
                if self.muted != is_muted {
                    self.controller.interrupt();
                    self.clock.reset();
                }
                self.muted = is_muted;
                // While a failed write rests, a new volume may be its own.
                if self.recover_at.is_none()
                    && volume_changed(actual, self.controller.applied_volume())
                {
                    self.controller.external_volume_change(actual)?;
                    self.clock.reset();
                }
            }
            Err(error) => {
                self.readback_ok = false;
                self.controller.interrupt();
                self.clock.reset();
                debug!("level: {error}");
            }
        }
        Ok(())
    }

    /// Returns false while a scheduled monitor restart is still pending, which
    /// means this iteration has nothing else to do.
    fn restart_monitor_if_due(&mut self) -> bool {
        let Some(at) = self.restart_at else {
            return true;
        };
        if Instant::now() < at {
            return false;
        }
        let old = std::mem::replace(&mut self.monitor, AudioMonitor::start(self.config.clone()));
        old.shutdown();
        self.bridge_monitor();
        self.monitor.set_active(true);
        self.restart_at = None;
        self.last_audio = Instant::now();
        self.clock.reset();
        true
    }

    fn schedule_restart(&mut self) {
        self.controller.interrupt();
        self.clock.reset();
        self.monitor.set_active(false);
        self.restart_at = Some(Instant::now() + Duration::from_secs(2));
    }

    fn handle_event(&mut self, event: Event) -> Result<(), String> {
        match event {
            Event::Frame(frame) if self.readback_ok => self.on_frame(&frame)?,
            Event::Frame(_) => {}
            Event::Recovering(message) => {
                self.controller.interrupt();
                self.clock.reset();
                debug!("level: {message}");
            }
            Event::Fatal(message) => {
                self.schedule_restart();
                warn!("level: monitor failed: {message}");
            }
        }
        Ok(())
    }

    fn on_frame(&mut self, frame: &SpectrumFrame) -> Result<(), String> {
        self.recover_from_failed_write()?;
        let Some((dt, discontinuity)) =
            self.clock
                .take(frame, hop_seconds(&self.config), Instant::now())
        else {
            return Ok(());
        };
        self.last_audio = Instant::now();
        if discontinuity {
            self.controller.interrupt();
        }
        let tilt = tilt_db(frame, &self.config.analyzer);
        let level_at_unity = f64::from(frame.peak_db) - self.controller.applied_db();
        // A missing spectrum cannot satisfy an existing profile. This remains a
        // heuristic, not speaker identification.
        let admissible = self.voice_profile.is_none_or(|profile| {
            tilt.is_some_and(|tilt| profile.admits(level_at_unity as f32, tilt as f32))
        });
        let step = self
            .controller
            .observe(f64::from(frame.peak_db), dt, self.muted, admissible)?;
        let volume_db = self.controller.applied_db();
        let curve = self.curves.heard(self.canceled);
        match step.speaker {
            Some(Speaker::Person) => curve.hear(&frame.bands_db, &self.applied, volume_db, dt),
            Some(Speaker::Quieter)
                if curve.hear_quieter(&frame.bands_db, &self.applied, volume_db, dt) =>
            {
                debug!("level: the person's voice, quieter: leveling from it");
                self.controller.person_is_quieter();
            }
            _ => {}
        }
        self.log_step(frame, &step, admissible);
        self.apply(step.requested_volume);
        Ok(())
    }

    fn log_step(&mut self, frame: &SpectrumFrame, step: &control::ControlStep, admissible: bool) {
        if self.last_log.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_log = Instant::now();
        debug!(
            "level: peak={:.1} speech={:.1} snr={:.1} p={:.2} volume={:.2} target={:.1} state={} admit={} modulation={:.1} primary={:?} floor_bound={}",
            frame.peak_db,
            step.features.speech_dbfs,
            step.features.snr_db,
            step.features.speech_probability,
            self.controller.applied_volume(),
            step.target_db,
            step.decision.state,
            admissible,
            self.controller.modulation_db(),
            self.controller.primary_dbfs(),
            self.controller.noise_is_upper_bound()
        );
    }

    /// Write the requested volume, no more often than the write interval. An
    /// actuator failure faults the controller rather than propagating: the
    /// daemon keeps metering and stops trying to move anything.
    fn apply(&mut self, requested: Option<f32>) {
        let Some(requested) = requested else { return };
        if self
            .last_write
            .is_some_and(|at| at.elapsed() < WRITE_INTERVAL)
        {
            return;
        }
        self.last_write = Some(Instant::now());
        match session::write_owned(
            self.source,
            self.meter,
            self.watch,
            &mut self.controller,
            requested,
        ) {
            Ok(session::WriteResult::Applied) => self.clock.after_write(),
            Ok(_) => {
                self.controller.interrupt();
                self.clock.reset();
                self.readback_ok = false;
            }
            Err(error) => {
                self.write_failed();
                warn!("level: volume write failed: {error}");
            }
        }
    }

    /// The volume a failed write set is unknown: nothing moves until
    /// [`Self::recover_from_failed_write`].
    fn write_failed(&mut self) {
        self.controller.actuator_fault();
        self.clock.reset();
        self.recover_at = Some(Instant::now() + WRITE_RETRY);
    }

    /// Go on from the volume the microphone reports, once a failed write
    /// rested.
    fn recover_from_failed_write(&mut self) -> Result<(), String> {
        if self.recover_at.is_none_or(|at| Instant::now() < at) {
            return Ok(());
        }
        let (actual, is_muted) = session::read_owned(self.source, self.watch)?;
        self.recover_at = None;
        self.controller.recover(actual)?;
        self.muted = is_muted;
        self.clock.reset();
        Ok(())
    }
}

/// The key BigSound's script gives the microphone `name`, its `node.name` and
/// port, as `capturing` tells it; the name alone while it tells none.
fn microphone_key(name: &str, capturing: Option<&str>) -> String {
    let told = capturing.map_or_default(Capturing::parse);
    Capturing::of(&told, name).map_or_else(|| name.to_owned(), |(key, _)| key.clone())
}

/// Whether `capturing` tells the microphone `name`'s filters after the echo
/// canceler.
fn after_canceler(name: &str, capturing: Option<&str>) -> bool {
    let told = capturing.map_or_default(Capturing::parse);
    Capturing::of(&told, name).is_some_and(|(_, told)| told.canceler)
}

/// Whether the card of the microphone `name` has a volume, as `capturing`
/// tells.
fn hardware_volume(name: &str, capturing: Option<&str>) -> Option<bool> {
    let told = capturing.map_or_default(Capturing::parse);
    Capturing::of(&told, name)?.1.hardware_volume
}

fn voice_profile(
    settings: &AppSettings,
    name: &str,
    chain: Option<&AppSettings>,
) -> Option<VoiceProfile> {
    calibration_for(settings, name)?.voice_profile(chain)
}

/// The level at 100% volume, in dBFS, of the voice a calibration measured.
fn measured_level(voice: VoiceProfile) -> f64 {
    f64::from(voice.floor_dbfs + VOICE_LEVEL_MARGIN_DB)
}

/// The level at 100% volume, in dBFS, a daemon starts from on the microphone
/// `key`: the last one heard, which a saved calibration forgets, else the one
/// `measured`.
fn known_level(key: &str, measured: Option<VoiceProfile>) -> Option<f64> {
    voice_memory::recall(key).or_else(|| measured.map(measured_level))
}

/// Whether two chains play the voice through the same filters.
fn same_filters(one: Option<&AppSettings>, other: Option<&AppSettings>) -> bool {
    let filters = |chain: &AppSettings| MicrophoneChain::of(chain);
    one.map(filters) == other.map(filters)
}

/// Whether `chain` plays Even out.
fn evens_out(chain: Option<&AppSettings>) -> bool {
    chain.is_some_and(|chain| chain.compressor.enabled && chain.compressor.intensity > 0.0)
}

/// Whether PipeWire applies all of `volume`, the `wpctl` fraction, of which
/// `software` is its own part, linear. Only below 100% does it tell: past it
/// PipeWire applies the excess on any microphone.
fn no_volume_of_its_own(volume: f32, software: f32) -> bool {
    let whole = volume.powi(3);
    (1e-6..0.95).contains(&whole) && (software - whole).abs() <= 0.01 * whole
}

/// A controller starting at `volume`, held inside `window` when somebody drew
/// one.
fn daemon_controller(
    volume: f32,
    window: Option<(f32, f32)>,
    chain: Option<&AppSettings>,
) -> Result<SourceController, String> {
    let mut controller = SourceController::new(
        volume,
        f64::from(CALIBRATION_TARGET_DBFS),
        noise_ceiling(chain),
    )?;
    if let Some((low, high)) = window
        && !controller.set_window(low, high)
    {
        return Err("range contains no writable nonzero volume".into());
    }
    Ok(controller)
}

fn drive(
    watch: &crate::services::pipewire::SourceWatch,
    wake: &mpsc::Sender<Wake>,
    wakes: &mpsc::Receiver<Wake>,
) -> Result<(), String> {
    let source = watch
        .actuated()
        .ok_or("no unambiguous real default microphone")?;
    let settings = AppSettings::load_strict().map_err(|e| e.to_string())?;
    if !settings.mic_calibration.follows(&source.node_name) {
        // Nothing to do until the default or the settings change; most
        // changes of the graph are neither.
        while let Ok(Wake::Graph) = wakes.recv() {
            if watch
                .actuated()
                .is_none_or(|now| now.node_name != source.node_name)
            {
                break;
            }
        }
        return Ok(());
    }
    let window = calibration_for(&settings, &source.node_name).and_then(|d| d.window());
    let meter = watch
        .meter_source(&source)
        .ok_or("no unambiguous microphone meter")?;
    let (told, revision) = watch.capturing();
    let chain = crate::services::mirror::voice_graph_settings(
        &source.node_name,
        &settings,
        told.as_deref(),
    )
    .map_err(|e| e.to_string())?;
    let (volume, muted) = session::read_owned(&source, watch)?;
    let mut controller = daemon_controller(volume, window, chain.as_ref())?;
    let key = microphone_key(&source.node_name, told.as_deref());
    let measured = voice_profile(&settings, &source.node_name, chain.as_ref());
    if let Some(level) = known_level(&key, measured) {
        controller.remember_voice(level);
    }
    let config = agc_monitor_config(&meter, filters_noise(chain.as_ref()))?;
    let applied = Applied::of(chain.as_ref(), &config.analyzer);
    let monitor = AudioMonitor::start(config.clone());
    let mutex = session::ActuatorMutex::open().map_err(|e| e.to_string())?;
    let now = Instant::now();
    let mut daemon = Daemon {
        watch,
        source: &source,
        meter: &meter,
        config,
        monitor,
        monitor_generation: 0,
        wake: wake.clone(),
        controller,
        clock: session::FrameClock::default(),
        voice_profile: window.and(measured),
        measured,
        curves: VoiceCurves::recall(&key),
        canceled: after_canceler(&source.node_name, told.as_deref()),
        undone: None,
        software_only: false,
        hardware_volume: hardware_volume(&source.node_name, told.as_deref()),
        applied,
        curve_owed: false,
        key,
        chain,
        capturing_revision: revision,
        muted,
        metering: false,
        idle_since: Some(now),
        last_audio: now,
        last_log: now,
        last_write: None,
        recover_at: None,
        restart_at: None,
        readback_ok: true,
        paused_for_calibration: false,
        enforce_range: true,
    };
    daemon.undo_evening();
    daemon.bridge_monitor();
    let result = daemon.run(&mutex, wakes);
    daemon.keep_voice();
    daemon.monitor.shutdown();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inotify_buffer_yields_whole_records() {
        let mut buffer = Vec::new();
        for (descriptor, name, padded) in [
            (1_i32, "settings.json.tmp", 20),
            (2, "microphone-chains.json", 24),
        ] {
            buffer.extend_from_slice(&descriptor.to_ne_bytes());
            buffer.extend_from_slice(&[0; 8]);
            buffer.extend_from_slice(&(padded as u32).to_ne_bytes());
            let mut field = name.as_bytes().to_vec();
            field.resize(padded, 0);
            buffer.extend(field);
        }
        let records: Vec<(i32, &[u8])> = events_in(&buffer)
            .map(|(descriptor, _, name)| (descriptor, name))
            .collect();
        assert_eq!(
            records,
            [
                (1, &b"settings.json.tmp"[..]),
                (2, b"microphone-chains.json")
            ]
        );
        assert_eq!(events_in(&buffer[..20]).count(), 0);
    }

    #[test]
    fn only_low_volumes_tell_a_software_volume() {
        for (volume, software, expected) in [
            (0.8, 0.512, true),
            (0.8, 1.0, false),
            (1.66, 4.574, false),
            (1.0, 1.0, false),
            (0.0, 0.0, false),
        ] {
            assert_eq!(
                no_volume_of_its_own(volume, software),
                expected,
                "{volume} {software}"
            );
        }
    }

    /// Replacing or removing a followed file wakes the daemon, in either
    /// folder; another file beside it does not.
    #[test]
    fn followed_files_wake_daemon() {
        let home = tempfile::tempdir().expect("a temporary folder");
        let files = [
            home.path().join("biglinux-microphone/settings.json"),
            home.path().join("bigsound/microphone-chains.json"),
        ];
        for file in &files {
            std::fs::create_dir(file.parent().unwrap()).expect("a folder");
        }
        let (wake, wakes) = mpsc::channel();
        let watcher = watch_settings(wake, &files).expect("the folders are watched");
        let replace = |path: &std::path::Path| {
            big_os_kit::storage::atomic_write_private(path, b"{}").expect("an atomic replace");
        };
        let woken = |within| matches!(wakes.recv_timeout(within), Ok(Wake::Settings));
        std::fs::write(home.path().join("bigsound/device-controls.json"), "{}")
            .expect("a file beside them");
        assert!(!woken(Duration::from_millis(300)), "another file");
        for file in &files {
            replace(file);
            assert!(woken(Duration::from_secs(5)), "{}", file.display());
        }
        std::fs::remove_file(&files[1]).expect("a chain written");
        assert!(woken(Duration::from_secs(5)), "the chains removed");
        drop(wakes);
        replace(&files[0]);
        watcher.join().expect("the watch ends");
    }

    /// A folder missing at the start, renamed aside, removed, or removed
    /// while something holds it open is followed again once it is made, and
    /// the daemon makes none itself.
    #[test]
    fn moved_or_late_folders_followed_again() {
        let home = tempfile::tempdir().expect("a temporary folder");
        let folder = home.path().join("biglinux-microphone");
        let files = [
            folder.join("settings.json"),
            home.path().join("bigsound/microphone-chains.json"),
        ];
        std::fs::create_dir(&folder).expect("the first folder");
        std::fs::write(home.path().join("bigsound"), "").expect("a file in the folder's place");
        let (wake, wakes) = mpsc::channel();
        let watcher = watch_settings(wake, &files).expect("the watch starts");
        let replace = |path: &std::path::Path| {
            big_os_kit::storage::atomic_write_private(path, b"{}").expect("an atomic replace");
        };
        let woken = |within| matches!(wakes.recv_timeout(within), Ok(Wake::Settings));
        let settle = || while woken(Duration::from_millis(300)) {};
        // The first replace makes the folder, the second replaces the file.
        let followed_again = |file: &std::path::Path, how: &str| {
            settle();
            replace(file);
            assert!(woken(Duration::from_secs(5)), "the folder {how}, made");
            settle();
            replace(file);
            assert!(
                woken(Duration::from_secs(5)),
                "the file in the folder {how}"
            );
        };
        replace(&files[0]);
        assert!(woken(Duration::from_secs(5)), "the first file");
        std::fs::remove_file(home.path().join("bigsound")).expect("the file removed");
        followed_again(&files[1], "missing at the start");
        big_os_kit::file_io::rename(&folder, home.path().join("biglinux-microphone.old"))
            .expect("the folder renamed aside");
        // The wake is sent after the folder is followed again: a daemon that
        // made one has made it by now.
        assert!(woken(Duration::from_secs(5)), "the folder renamed aside");
        assert!(!folder.exists(), "the daemon made no folder");
        followed_again(&files[0], "renamed aside");
        std::fs::remove_dir_all(&folder).expect("the folder removed");
        followed_again(&files[0], "removed");
        let held = std::fs::read_dir(&folder).expect("the folder held open");
        std::fs::remove_dir_all(&folder).expect("the held folder removed");
        followed_again(&files[0], "removed while held open");
        drop(held);
        drop(wakes);
        replace(&files[0]);
        watcher.join().expect("the watch ends");
    }

    /// The journey a pass exists for: a webcam left at 30% whose voice arrives at -45 dBFS when the
    /// volume is at 100%. Nothing short of the top is enough for it.
    #[test]
    fn pass_lifts_weak_microphone_while_talking() {
        const DT: f64 = 0.05;
        let base_db = control::wpctl_to_db(0.3);
        let mut policy = GainPolicy::new(pass_config(base_db, None)).unwrap();
        let mut extractor = FeatureExtractor::new();
        let mut applied_db = base_db;
        for _ in 0..40 {
            extractor.observe(-95.0 + applied_db, applied_db - base_db, DT, true);
        }
        for i in 0..300 {
            // 15 s of ordinary speech, as the converter reports it at whatever
            // volume is currently set. A pass allows 8 s plus grace while it is
            // still climbing, which is what this journey needs.
            let voice = -45.0 + [-6.0, -3.0, 0.0, -3.0][(i / 3) % 4];
            let gain = applied_db - base_db;
            let features = extractor.observe(voice + applied_db, gain, DT, true);
            let decision = policy.update(&features, DT).unwrap();
            applied_db = (base_db + decision.digital_gain_db)
                .clamp(control::MIN_VOL_DB, control::MAX_VOL_DB);
        }
        let volume = control::db_to_wpctl(applied_db);
        assert!(volume > 2.9, "15 s of talking only reached {volume}");
    }
}
