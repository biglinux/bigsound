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
use bigsound_core::microphone_chains::{Chain, MicrophoneChains};
use bigsound_core::sound::Sound;
use bigsound_core::state_files::Files;

use crate::config::{APP_ID, AppSettings, MicrophoneChain};
use crate::pipeline::capture::{self, Missing};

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
/// microphone whose key is `calibrated` is calibrated: its noise filter on
/// at full strength with the voice gate, so the level measured is the voice
/// alone, in an entry marked [`bigsound_core::metadata::CALIBRATING`]. Only
/// the mirror changes, and the next publish puts its chain back. Returns
/// that chain's compressor amount.
///
/// # Errors
///
/// Those of [`publish_mirror`].
pub fn publish_for_calibration(calibrated: &str) -> Result<f32, Error> {
    let mut compression = 0.0;
    Sound::connect(IDENTITY)?.change_mirror(|files, written| {
        let settings = load_settings()?;
        let mut own = played(&settings, &files.microphone_chains)?;
        let (played, _) = microphone_settings(&settings, &files.microphone_chains, calibrated)?;
        let calibrating = measured(played);
        compression = calibrating.compressor.amount();
        own.insert(calibrated.to_owned(), calibrating);
        Ok(capture::capture_writes(
            written,
            &settings,
            &own,
            super::voice_print::missing(),
            Some(calibrated),
        ))
    })?;
    Ok(compression)
}

/// What a microphone that plays `played` plays while it is calibrated: its
/// noise filter, which runs the voice gate, at full strength, whatever the
/// settings ask. With the microphones' switch off it plays that filter alone:
/// the person records without effects, so none may move the level it sets.
fn measured(mut played: AppSettings) -> AppSettings {
    if played.mic_bypass {
        crate::pipeline::cascade_mic_off(&mut played);
        played.mic_bypass = false;
    }
    let noise = &mut played.noise_reduction;
    noise.enabled = true;
    // VoxLock keeps one voice, which a first calibration may not have.
    noise.only_my_voice = false;
    noise.strength = 1.0;
    // A gate that only lowers what it takes for no voice leaves it loud enough
    // for the pass to level: music 40 dB down is still far above the gate's
    // silence. Muted whole, it leaves the pass nothing but the voice.
    noise.voice_gate_depth_db = crate::config::VOICE_GATE_DEPTH_MAX;
    played
}

/// Each chain of `chains` with Only my voice on turns it off, the rest of
/// it as it plays over `settings`.
fn without_voxlock(chains: &mut MicrophoneChains, settings: &AppSettings) -> Result<(), Error> {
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
    AppSettings::load_strict()
        .map_err(|e| Error::Failed(format!("reading the microphone settings: {e}")))
}

/// What each microphone with its own chain of `chains` plays, by its key:
/// `settings` with that chain in place of theirs.
///
/// # Errors
///
/// [`Error::Failed`] naming the first microphone whose chain does not read.
fn played(
    settings: &AppSettings,
    chains: &MicrophoneChains,
) -> Result<BTreeMap<String, AppSettings>, Error> {
    chains
        .iter()
        .map(|(key, chain)| Ok((key.clone(), chain_of(key, chain)?.over(settings))))
        .collect()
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
    Ok((settings, own))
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

/// The settings the voice graph of microphone `name`, a `node.name`, plays:
/// `settings` under its own chain; `None` while BigSound's script tells
/// the raw device plays.
///
/// # Errors
///
/// Those of [`bigsound_core::sound::read_runtime`] and
/// [`bigsound_core::state_files::microphone_chains`], and [`Error::Failed`]
/// when the microphone's chain does not read.
pub fn voice_graph_settings(
    name: &str,
    settings: &AppSettings,
) -> Result<Option<AppSettings>, Error> {
    let Some(runtime) = bigsound_core::sound::read_runtime(IDENTITY)? else {
        return Ok(None);
    };
    let told = Capturing::told(&runtime);
    let Some((key, _)) =
        Capturing::of(&told, name).filter(|(_, told)| told.graph == capture::VOICE_GRAPH)
    else {
        return Ok(None);
    };
    let chains = bigsound_core::state_files::microphone_chains()?;
    let (played, _) = microphone_settings(settings, &chains, key)?;
    // A switch just turned off reaches the files before the script drops
    // the graph.
    Ok(capture::filter_wanted(&played).then_some(played))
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

    /// A calibration runs the noise filter at full strength, and with it the
    /// voice gate muting whole, even where the microphone's own chain or the
    /// microphones' switch turned the filter off; with the switch off it runs
    /// that filter alone, the compressor and the equalizer that would change
    /// the level out.
    #[test]
    fn calibration_runs_the_voice_gate() {
        let mut settings = AppSettings::default();
        settings.noise_reduction.enabled = false;
        settings.noise_reduction.strength = 0.5;
        settings.equalizer.enabled = true;
        assert!(settings.equalizer.choose("voice_boost"));
        let own = MicrophoneChain::of(&settings).over(&settings);
        let switched_off = AppSettings {
            mic_bypass: true,
            ..settings
        };
        let (mut amounts, mut shaped) = (Vec::new(), Vec::new());
        for played in [own, switched_off] {
            let entry = capture::every_microphone(&measured(played), None);
            assert_eq!(entry["graph"], capture::VOICE_GRAPH);
            // 60 dB and more mutes whole (VOICE_GATE_DEPTH_MAX).
            assert_eq!(entry["params"]["voice:Voice gate depth (dB)"], 60.0);
            assert_eq!(entry["params"]["voice:Attenuation Limit (dB)"], 30.0);
            amounts.push(entry["params"]["bigloud:amount"].as_f64());
            let params = entry["params"].as_object().unwrap();
            shaped.push(params.iter().any(|(name, gain)| {
                name.starts_with("voiceeq:") && name.ends_with(" gain") && gain != 0.0
            }));
        }
        assert!(
            amounts[0].unwrap() > 0.0,
            "the own chain's compressor plays"
        );
        assert_eq!(amounts[1], Some(0.0), "the switched-off chain's does not");
        assert_eq!(shaped, [true, false], "the equalizer, own and switched off");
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
