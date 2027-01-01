//! The microphones' keys of BigSound's `bigsound-devices` mirror (see
//! [`crate::pipeline::capture`]), published by BigSound's own writer,
//! `Sound::change_mirror`, under the lock of BigSound's files. The
//! settings are read under that lock, so the last publisher read the newest
//! file. A caller never holds the settings' lock while it publishes: the two
//! locks are never nested. Each microphone's own chain changes here too,
//! in BigSound's files under the same lock. What BigSound's script tells
//! back of each microphone, `capturing`, is read here as well.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use bigsound_audio::Identity;
use bigsound_core::Error;
use bigsound_core::metadata::{Capturing, Entries};
use bigsound_core::microphone_chains::{Chain, EqPoint, MicrophoneChains};
use bigsound_core::sound::Sound;
use bigsound_core::state_files::Files;

use crate::config::{
    APP_ID, AppSettings, GainSafety, MicrophoneChain, NoiseModel, NoiseReductionConfig,
    VOICE_GATE_DEPTH_MAX,
};
use crate::pipeline::capture::{self, Missing};
use crate::voice_curve::Curves;

/// The microphone app on PipeWire.
pub const IDENTITY: Identity = Identity {
    app_id: APP_ID,
    app_name: "biglinux-microphone",
    meter_name: "biglinux-microphone.mirror",
};

/// Connect as the microphone app and publish (see [`publish_mirror_with`]).
///
/// # Errors
///
/// Those of [`Sound::connect`] and [`publish_mirror_with`].
pub fn publish_mirror() -> Result<(), Error> {
    publish_mirror_with(&mut Sound::connect(IDENTITY)?)
}

/// [`publish_mirror`] while WirePlumber starts, waiting up to `patience`
/// for it to create BigSound's metadata.
///
/// # Errors
///
/// Those of [`Sound::connect_within`] and [`publish_mirror_with`].
pub fn publish_mirror_within(patience: Duration) -> Result<(), Error> {
    publish_mirror_with(&mut Sound::connect_within(IDENTITY, patience)?)
}

/// Bring the microphones' keys of the mirror in line with the settings and
/// each microphone's own chain, read under the lock of BigSound's files.
///
/// # Errors
///
/// [`Error::Failed`] when the settings or a chain cannot be read; those of
/// [`Sound::change_mirror`], [`Error::Busy`] among them while another
/// program holds BigSound's lock. Nothing is published then.
pub fn publish_mirror_with(sound: &mut Sound) -> Result<(), Error> {
    sound.change_mirror(published)
}

/// The microphones' keys for `files`, read under the lock, against
/// `written`, the mirror's entries now.
fn published(files: &Files, written: &Entries) -> Result<Vec<(String, Option<String>)>, Error> {
    let settings = load_settings()?;
    Ok(capture::capture_writes(
        written,
        &settings,
        &played(&settings, &files.microphone_chains)?,
        super::voice_print::missing(),
        None,
    ))
}

/// `settings` with every filter of the microphone's graph off, the voice
/// gate among them.
fn unfiltered(settings: &AppSettings) -> AppSettings {
    AppSettings {
        mic_bypass: true,
        ..settings.clone()
    }
}

/// Publish the microphones' keys as [`publish_mirror`] does, for while a
/// voice is recorded: the microphone whose key is `recorded` plays no
/// filter, and no microphone plays VoxLock, so that its graphs load anew at
/// the publish that follows the recording, which is when the plugin reads
/// the voice.
///
/// # Errors
///
/// Those of [`publish_mirror`].
pub fn publish_for_voice_recording(recorded: Option<&str>) -> Result<(), Error> {
    Sound::connect(IDENTITY)?.change_mirror(|files, written| {
        let settings = load_settings()?;
        let mut own = played(&settings, &files.microphone_chains)?;
        if let Some(key) = recorded {
            own.insert(key.to_owned(), unfiltered(&settings));
        }
        Ok(capture::capture_writes(
            written,
            &settings,
            &own,
            Some(Missing::Voice),
            None,
        ))
    })
}

/// The key BigSound's script gives `microphone`, a `node.name`, when it
/// handles it.
#[must_use]
pub fn script_key(microphone: &str) -> Option<String> {
    let runtime = bigsound_core::sound::read_runtime(IDENTITY).ok()??;
    Capturing::of(&Capturing::told(&runtime), microphone).map(|(key, _)| key.clone())
}

/// Publish the microphones' keys as [`publish_mirror`] does, for while the
/// microphone whose key is `calibrated` is calibrated: whatever its settings
/// ask, it plays DPDFNet, the high-quality noise filter, at full strength
/// with its voice gate, and nothing after it, in an entry marked
/// [`bigsound_core::metadata::CALIBRATING`]. Only the mirror changes, and the
/// next publish puts its chain back.
///
/// # Errors
///
/// Those of [`publish_mirror`].
pub fn publish_for_calibration(calibrated: &str) -> Result<(), Error> {
    Sound::connect(IDENTITY)?.change_mirror(|files, written| {
        let settings = load_settings()?;
        let mut own = played(&settings, &files.microphone_chains)?;
        own.insert(calibrated.to_owned(), noise_filter_alone());
        Ok(capture::capture_writes(
            written,
            &settings,
            &own,
            super::voice_print::missing(),
            Some(calibrated),
        ))
    })
}

/// Whether the mirror still holds the entry [`publish_for_calibration`]
/// marked for the microphone whose key is `calibrated`: only another publish
/// takes the mark out.
///
/// # Errors
///
/// Those of [`Sound::connect`] and [`Sound::device_entries`].
pub fn calibration_kept(calibrated: &str) -> Result<bool, Error> {
    let entries = Sound::connect(IDENTITY)?.device_entries()?;
    Ok(entries
        .get(&bigsound_core::metadata::microphone_key(calibrated))
        .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .is_some_and(|entry| entry[bigsound_core::metadata::CALIBRATING] == true))
}

/// What a microphone plays while it is calibrated (see
/// [`publish_for_calibration`]). The capture volume is set on the voice
/// alone; the equalizer, compressor and limiter adjust it in software.
fn noise_filter_alone() -> AppSettings {
    let mut chain = AppSettings::default();
    crate::pipeline::cascade_mic_off(&mut chain);
    chain.gain_safety = GainSafety::Unrestricted;
    let model = NoiseModel::Dpdfnet;
    chain.noise_reduction = NoiseReductionConfig {
        enabled: true,
        model,
        strength: 1.0,
        // A gate that only lowers what it takes for no voice leaves it loud
        // enough for the pass to level: music 40 dB down is still far above
        // the gate's silence. Muted whole, it leaves the pass nothing but the
        // voice.
        voice_gate_depth_db: VOICE_GATE_DEPTH_MAX,
        voice_sensitivity: model.voice_sensitivity(),
        ..NoiseReductionConfig::default()
    };
    chain
}

/// Each chain of `chains` with Only my voice on turns it off, the rest of
/// it as it plays over `settings`.
///
/// # Errors
///
/// [`Error::Failed`] naming the first microphone whose chain does not read.
pub(super) fn without_voxlock(
    chains: &mut MicrophoneChains,
    settings: &AppSettings,
) -> Result<(), Error> {
    let mut changed = Vec::new();
    for (key, chain) in chains.iter() {
        let mut chain = chain_of(key, chain)?;
        if chain.shared_sensitivity {
            chain.noise_reduction.voice_sensitivity = settings.noise_reduction.voice_sensitivity;
        }
        if std::mem::take(&mut chain.noise_reduction.only_my_voice) {
            changed.push((key.clone(), chain.to_chain()));
        }
    }
    for (key, chain) in changed {
        chains.set(&key, chain)?;
    }
    Ok(())
}

/// Every microphone's own chain turns Only my voice off, and the
/// microphones' keys are published, under the lock of BigSound's files.
///
/// # Errors
///
/// Those of [`Sound::connect`] and [`Sound::change_with`]: nothing changed
/// then.
pub fn chains_without_voxlock() -> Result<(), Error> {
    Sound::connect(IDENTITY)?.change_with(
        |files, _, _| without_voxlock(&mut files.microphone_chains, &load_settings()?),
        published,
    )
}

fn load_settings() -> Result<AppSettings, Error> {
    AppSettings::load().map_err(|e| {
        e.downcast()
            .unwrap_or_else(|e| Error::Failed(format!("reading the microphone settings: {e}")))
    })
}

/// What each microphone with its own chain of `chains`, or a curve learned
/// from the voice on it, plays, by its key: `settings` with them in place of
/// theirs.
///
/// # Errors
///
/// [`Error::Failed`] naming the first microphone whose chain does not read.
fn played(
    settings: &AppSettings,
    chains: &MicrophoneChains,
) -> Result<BTreeMap<String, AppSettings>, Error> {
    let curves = Curves::kept();
    let mut own = chains
        .iter()
        .map(|(key, chain)| Ok((key.clone(), chain_of(key, chain)?.over(settings))))
        .collect::<Result<BTreeMap<_, _>, Error>>()?;
    for key in curves.microphones() {
        if let Some(learned) = curves.over(key, own.get(key).unwrap_or(settings)) {
            own.insert(key.clone(), learned);
        }
    }
    Ok(own)
}

/// The points learned that microphone `key` plays under `settings`, its own
/// chain's; empty while none does.
#[must_use]
pub fn learned_points(key: &str, settings: &AppSettings) -> Vec<EqPoint> {
    let Some(learned) = Curves::kept().over(key, settings) else {
        return Vec::new();
    };
    let canceled = bigsound_core::sound::read_runtime(IDENTITY)
        .ok()
        .flatten()
        .is_some_and(|runtime| {
            Capturing::told(&runtime)
                .get(key)
                .is_some_and(|told| told.canceler)
        });
    as_heard(learned, canceled).equalizer.points
}

/// `settings` with the points that play, after the echo canceler while
/// `canceled`, as its only ones.
fn as_heard(mut settings: AppSettings, canceled: bool) -> AppSettings {
    let after = settings.equalizer.canceled_points.take();
    if canceled && let Some(points) = after {
        settings.equalizer.points = points;
    }
    settings
}

fn chain_of(key: &str, chain: &Chain) -> Result<MicrophoneChain, Error> {
    MicrophoneChain::parse(chain)
        .map_err(|e| Error::Failed(format!("the settings of microphone {key}: {e}")))
}

/// What microphone `key` plays: `settings`, with its own chain of `chains`
/// when it has one, and whether it has.
///
/// # Errors
///
/// [`Error::Failed`] when its chain does not read.
pub fn microphone_settings(
    settings: &AppSettings,
    chains: &MicrophoneChains,
    key: &str,
) -> Result<(AppSettings, bool), Error> {
    match chains.get(key) {
        Some(chain) => Ok((chain_of(key, chain)?.over(settings), true)),
        None => Ok((settings.clone(), false)),
    }
}

/// What microphone `key` plays once `change` is made on it, and whether it
/// has its own chain, read now without the lock: what a slider being
/// dragged publishes before the files change.
///
/// # Errors
///
/// [`Error::Refused`] with what `change` refuses; [`Error::Failed`] when
/// the settings or the files cannot be read.
pub fn changed_settings(
    key: &str,
    change: impl FnOnce(&mut AppSettings) -> Result<(), String>,
) -> Result<(AppSettings, bool), Error> {
    let (mut settings, own) =
        microphone_settings(&load_settings()?, &Files::read()?.microphone_chains, key)?;
    change(&mut settings).map_err(Error::Refused)?;
    let learned = Curves::kept().over(key, &settings);
    Ok((learned.unwrap_or(settings), own))
}

/// Make `change` on the chain microphone `key` plays, which becomes its
/// own, starting from the app's when it had none, and publish the
/// microphones' keys, under the lock of BigSound's files.
///
/// # Errors
///
/// [`Error::Refused`] with what `change` refuses; those of
/// [`Sound::connect`] and [`Sound::change_with`]: nothing changed then.
pub fn change_chain(
    key: &str,
    change: impl FnOnce(&mut AppSettings) -> Result<(), String>,
) -> Result<(), Error> {
    Sound::connect(IDENTITY)?.change_with(
        |files, _, _| {
            let (mut settings, _) =
                microphone_settings(&load_settings()?, &files.microphone_chains, key)?;
            change(&mut settings).map_err(Error::Refused)?;
            files
                .microphone_chains
                .set(key, MicrophoneChain::of(&settings).to_chain())
        },
        published,
    )
}

/// Microphone `key` follows the app's settings again, published under the
/// lock of BigSound's files.
///
/// # Errors
///
/// Those of [`Sound::connect`] and [`Sound::change_with`].
pub fn reset_chain(key: &str) -> Result<(), Error> {
    Sound::connect(IDENTITY)?.change_with(
        |files, _, _| {
            files.microphone_chains.remove(key);
            Ok(())
        },
        published,
    )
}

/// How often [`wait_told`] reads what the script tells.
const TOLD_EVERY: Duration = Duration::from_millis(100);

/// What BigSound's script tells of the microphone `name` once `accept` takes
/// it, read until `within` passes; `None` when it did not in time.
///
/// # Errors
///
/// Those of [`bigsound_core::sound::read_runtime`].
pub fn wait_told(
    name: &str,
    within: Duration,
    accept: impl Fn(&Capturing) -> bool,
) -> Result<Option<Capturing>, Error> {
    let deadline = Instant::now() + within;
    loop {
        let runtime = bigsound_core::sound::read_runtime(IDENTITY)?.unwrap_or_default();
        if let Some((_, told)) = Capturing::of(&Capturing::told(&runtime), name)
            && accept(told)
        {
            return Ok(Some(told.clone()));
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        std::thread::sleep(TOLD_EVERY);
    }
}

/// The settings the voice graph of microphone `name`, a `node.name`, plays,
/// as `capturing`, the text of BigSound's script's entry, tells: the
/// calibration's chain in an entry marked calibrating, otherwise `settings`
/// under the microphone's own chain; `None` while the raw device plays.
///
/// # Errors
///
/// Those of [`bigsound_core::state_files::microphone_chains`], and
/// [`Error::Failed`] when the microphone's chain does not read.
pub fn voice_graph_settings(
    name: &str,
    settings: &AppSettings,
    capturing: Option<&str>,
) -> Result<Option<AppSettings>, Error> {
    let told = capturing.map_or_default(Capturing::parse);
    let Some((key, told)) =
        Capturing::of(&told, name).filter(|(_, told)| told.graph == capture::VOICE_GRAPH)
    else {
        return Ok(None);
    };
    // A failed restore leaves the calibration's chain playing.
    if told.calibrating {
        return Ok(Some(noise_filter_alone()));
    }
    let chains = bigsound_core::state_files::microphone_chains()?;
    let (played, _) = microphone_settings(settings, &chains, key)?;
    // A switch just turned off reaches the files before the script drops
    // the graph.
    let leveled = !played.mic_bypass && settings.mic_calibration.follows(name);
    if !leveled && !capture::filter_wanted(&played) {
        return Ok(None);
    }
    let learned = Curves::kept().over(key, &played);
    Ok(Some(as_heard(learned.unwrap_or(played), told.canceler)))
}

/// Whether BigSound's script tells that the microphone `name` plays its
/// voice graph, in its converter or the echo canceler's; false while that
/// cannot be read.
#[must_use]
pub fn voice_graph_on(name: &str) -> bool {
    let Ok(Some(runtime)) = bigsound_core::sound::read_runtime(IDENTITY) else {
        return false;
    };
    Capturing::of(&Capturing::told(&runtime), name)
        .is_some_and(|(_, told)| told.graph == capture::VOICE_GRAPH)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::NoiseModel;

    /// Deleting the voice turns Only my voice off in each own chain and
    /// keeps its other choices; chains without it stay as they were.
    #[test]
    fn deleted_voice_leaves_no_voxlock_chain() {
        let mut settings = AppSettings::default();
        settings.noise_reduction.model = NoiseModel::Dpdfnet;
        settings.noise_reduction.only_my_voice = true;
        settings.noise_reduction.strength = 0.4;
        settings.compressor.enabled = true;
        let voxlock = MicrophoneChain::of(&settings);
        settings.noise_reduction.only_my_voice = false;
        let dpdfnet = MicrophoneChain::of(&settings);
        let mut chains = MicrophoneChains::default();
        chains.set("alsa_input.a::mic", voxlock.to_chain()).unwrap();
        chains.set("alsa_input.b", dpdfnet.to_chain()).unwrap();

        without_voxlock(&mut chains, &settings).unwrap();
        for (key, chain) in chains.iter() {
            assert_eq!(chain_of(key, chain).unwrap(), dpdfnet, "{key}");
        }
    }

    /// A calibration plays DPDFNet at its cap with the voice gate muting
    /// whole, and every other filter at unity: no high-pass, gate,
    /// compression, limiter or equalizer.
    #[test]
    fn calibration_plays_noise_filter_alone() {
        let entry = capture::every_microphone(&noise_filter_alone(), None);
        assert_eq!(entry["graph"], capture::VOICE_GRAPH);
        assert_eq!(entry["model"], "dpdfnet");
        let params = entry["params"].as_object().unwrap();
        let param = |name: &str| params[name].as_f64().unwrap();
        // DPDFNet's 48 dB cap, and 60 dB and more mutes whole.
        assert_eq!(param("voice:Attenuation Limit (dB)"), 48.0);
        assert_eq!(param("voice:Voice gate depth (dB)"), 60.0);
        assert_eq!(
            param("voice:Voice sensitivity (1 sensitive, 3 normal, 5 strict)"),
            1.0
        );
        assert_eq!(param("bigloud:even"), 0.0);
        assert_eq!(param("bigloud:limiter"), 0.0);
        let gains: Vec<_> = params
            .iter()
            .filter(|(name, _)| name.starts_with("voiceeq:") && name.ends_with(" gain"))
            .map(|(_, gain)| gain.as_f64().unwrap())
            .collect();
        assert_eq!(gains, [0.0; 12]);
        assert_eq!(param("voiceeq:preamp"), 0.0);
    }

    /// A microphone whose entry still carries a calibration's chain plays
    /// that chain, whatever its own settings ask.
    #[test]
    fn calibrating_entry_bounds_by_calibration() {
        let mut settings = AppSettings::default();
        settings.compressor.enabled = true;
        let capturing = r#"{"alsa_input.a::mic": {"graph": "voice", "calibrating": true}}"#;
        let played = voice_graph_settings("alsa_input.a", &settings, Some(capturing)).unwrap();
        assert_eq!(played, Some(noise_filter_alone()));
        let raw = r#"{"alsa_input.a::mic": {"graph": "original", "calibrating": true}}"#;
        let played = voice_graph_settings("alsa_input.a", &settings, Some(raw)).unwrap();
        assert_eq!(played, None, "the raw device plays");
    }

    /// While a voice is recorded its microphone plays no filter, the voice
    /// gate included, whatever the settings ask, and a microphone with Only
    /// my voice on plays its noise filter alone.
    #[test]
    fn recording_takes_filters_out() {
        let mut settings = AppSettings::default();
        settings.noise_reduction.only_my_voice = true;
        settings.compressor.enabled = true;
        let recorded = capture::every_microphone(&unfiltered(&settings), Some(Missing::Voice));
        assert_eq!(
            recorded,
            serde_json::json!({ "graph": bigsound_core::metadata::ORIGINAL_GRAPH })
        );
        let other = capture::every_microphone(&settings, Some(Missing::Voice));
        assert_eq!(other["model"], "dfn3");
    }
}
