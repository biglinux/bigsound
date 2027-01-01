//! Every change the command line and the window make to the person's
//! state. Each function changes [`Files`] as they were read under the lock,
//! given the profiles there and `runtime`, the entries of the
//! [`METADATA`](crate::metadata::METADATA) metadata as read when acting
//! (`None` while WirePlumber does not run BigSound's configuration): the
//! caller runs it inside [`crate::state_files::write`] and publishes the
//! mirror it leaves (see [`crate::metadata::mirror_writes`]).

use crate::adjustments::{Output, SYNC_MS, TOGETHER_LIMIT, valid_output_name};
use crate::controls::{
    AZIMUTH, DEPTH, ELEVATION, POINT_CONTROLS, VOICE, control_value, depth_controls, with_defaults,
};
use crate::correction::{Corrections, Headphone, Hearing};
use crate::head_model::{HeadModel, Hrtf};
use crate::metadata::{Entries, Listening, choice_entry, entry_key};
use crate::microphone_chains::MicrophoneChains;
use crate::presets::{
    PRESETS_LIMIT, after_deleting, check_preset_name, new_preset_path, parse_preset, preset_file,
    unique_name,
};
use crate::profiles::{
    ORIGINAL, PROFILE_VERSION, Profile, Target, adjustment, corrected_base, original_profile,
    playing,
};
use crate::state_files::{Files, VOICE_PROGRAMS_LIMIT, user_profiles_dir, valid_voice_program};
use crate::{Error, heads};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// Every profile by name, bundled ones and user presets (see
/// [`crate::profiles::load_profiles`]).
pub type Profiles = HashMap<String, Profile>;

/// What the device in use plays.
#[derive(Clone, Debug)]
pub struct Playing {
    /// Its key, as `listening` names it and the files remember it.
    pub key: String,
    /// The profile it plays, with every control and the head model as it
    /// plays them.
    pub profile: Profile,
    /// The person chose `profile`; `false` while it plays what Automatic
    /// picks.
    pub chosen: bool,
    /// It has more than two channels, so it takes no profile but Original
    /// sound.
    pub multichannel: bool,
}

/// What the device `listening` tells of plays, as `files` remember it (see
/// [`playing`]); `None` without one.
pub fn playing_now(
    files: &Files,
    profiles: &Profiles,
    listening: Option<&Listening>,
) -> Option<Playing> {
    let listening = listening?;
    if listening.multichannel {
        return Some(Playing {
            key: listening.key.clone(),
            profile: original_profile(),
            chosen: false,
            multichannel: true,
        });
    }
    let entry = files.adjustments.get(&listening.key);
    let (mut profile, chosen) = playing(profiles, entry, listening.automatic.as_deref())?;
    profile.params = with_defaults(&profile.params);
    Some(Playing {
        key: listening.key.clone(),
        profile,
        chosen,
        multichannel: false,
    })
}

/// What the device in use plays, or why there is none to change:
/// [`Error::NotLoaded`] without BigSound's runtime metadata,
/// [`Error::NoDevice`] while it tells of no device.
///
/// # Errors
///
/// Those above.
pub fn in_use(
    files: &Files,
    profiles: &Profiles,
    runtime: Option<&Entries>,
) -> Result<Playing, Error> {
    let runtime = runtime.ok_or(Error::NotLoaded)?;
    playing_now(files, profiles, Listening::told(runtime).as_ref()).ok_or(Error::NoDevice)
}

/// `model`, or the first model when it is a SOFA file not on this computer, or
/// one whose sets are not built: choosing it builds them (see [`head_model`]),
/// and so does `bigsound sync`; rendering an entry does not. What a device's
/// entry plays, while its files keep the model chosen.
pub fn playable(model: &HeadModel) -> HeadModel {
    match model {
        HeadModel::Own { sofa } if heads::find(&sofa.sha256).is_none() => {
            crate::redact::warn(&format!(
                "head model file '{}' ({}) is not in {}; its device plays the first \
                 model until it is loaded again",
                crate::state::printable(&sofa.name),
                sofa.sha256,
                heads::dir().display()
            ));
            HeadModel::default()
        }
        HeadModel::Own { sofa } if !heads::has_sets(&sofa.sha256) => {
            crate::redact::warn(&format!(
                "head model '{}' has no impulse responses built yet; its device plays \
                 the first model until it is chosen again or WirePlumber restarts, \
                 which builds them",
                crate::state::printable(&sofa.name)
            ));
            HeadModel::default()
        }
        model => model.clone(),
    }
}

/// Remember that the device in use plays `played`, chosen or not.
fn remember(
    files: &mut Files,
    profiles: &Profiles,
    key: &str,
    played: &Profile,
    chosen: bool,
) -> Result<(), Error> {
    let base = profiles
        .get(&played.name)
        .ok_or_else(|| Error::Failed(format!("profile '{}' is gone", played.name)))?;
    let corrections = corrections_of(files, key);
    let mut next = adjustment(key, played, &corrected_base(base, &corrections), chosen);
    // A headphone correction plays no voicing, so what plays does not tell
    // that these points hold it: it would come back over them once the
    // correction goes.
    let voiced = files.adjustments.get(key).is_some_and(|entry| {
        let plays_custom = || {
            entry
                .custom_curve
                .iter()
                .all(|(name, gain)| name == VOICE || played.params.get(name) == Some(gain))
        };
        entry.changes.contains_key(VOICE)
            || entry.custom_curve.get(VOICE) == Some(&0.0) && plays_custom()
    });
    if voiced && corrections.headphone_playing().is_some() && next.shaped() {
        next.changes.entry(VOICE.to_string()).or_insert(0.0);
    }
    files.adjustments.remember(next);
    Ok(())
}

/// The corrections of device `key`; none while it is not remembered.
fn corrections_of(files: &Files, key: &str) -> Corrections {
    files
        .adjustments
        .get(key)
        .map(|entry| entry.corrections.clone())
        .unwrap_or_default()
}

/// Whether `now` plays Original sound only because Automatic does not know
/// what the output is, as `runtime` tells.
fn unknown_original(now: &Playing, runtime: Option<&Entries>) -> bool {
    now.profile.name == ORIGINAL
        && !now.chosen
        && runtime
            .and_then(Listening::told)
            .is_some_and(|listening| listening.unknown && listening.key == now.key)
}

/// Answer for the output of `now` that it is a headphone, as a correction
/// for headphones says, and play what Automatic then picks for it.
fn take_for_headphone(
    files: &mut Files,
    profiles: &Profiles,
    now: &mut Playing,
) -> Result<(), Error> {
    answer(files, &now.key, |output| {
        output.headphone = true;
        output.speaker = false;
    })?;
    let name = Target::Headphones.bundled_profile();
    let mut profile = profiles
        .get(name)
        .cloned()
        .ok_or_else(|| Error::Failed(format!("profile '{name}' is gone")))?;
    profile.params = with_defaults(&profile.params);
    now.profile = profile;
    Ok(())
}

/// Refuse a profile on an output of more than two channels, which plays
/// Original sound whatever is chosen.
fn check_stereo(now: &Playing) -> Result<(), Error> {
    if now.multichannel {
        return Err(Error::Refused(
            "the device in use has more than two channels, which BigSound plays as they come: \
             its optimizations are for stereo"
                .into(),
        ));
    }
    Ok(())
}

/// Refuse a change of the controls, head model or a preset of them while
/// `now` plays Original sound, which has nothing to adjust.
fn check_tunable(now: &Playing, what: &str) -> Result<(), Error> {
    check_stereo(now)?;
    if now.profile.name == ORIGINAL {
        return Err(Error::Refused(format!(
            "the device in use plays Original sound, which has {what}; \
             choose another optimization first"
        )));
    }
    Ok(())
}

/// Turn processing on or off.
pub fn set_enabled(files: &mut Files, enabled: bool) {
    files.enabled = enabled;
}

/// Bring BigSound's settings back to a first start's: processing on, every
/// device in Automatic with nothing changed and nothing said of it, no
/// outputs playing together, no program in voice cleanup and no microphone
/// with a chain of its own. Headphone corrections, hearing adjustments (with
/// the answer that their output is a headphone), presets and head models
/// stay; the microphone app's own settings are
/// [`crate::microphone_chains::reset_preferences`]'s.
pub fn reset_to_defaults(files: &mut Files) {
    files.enabled = true;
    files.adjustments.reset_keeping_corrections();
    files.voice_programs.clear();
    files.microphone_chains = MicrophoneChains::default();
}

/// Remember `program` for Voice, or forget it: every stream of the program
/// plays through the filter, now and after a login (see [`crate::voice`]).
///
/// # Errors
///
/// [`Error::Refused`] for a name a program cannot have (see
/// [`valid_voice_program`]); [`Error::LimitsExceeded`] for a new program
/// past [`VOICE_PROGRAMS_LIMIT`].
pub fn remember_voice_program(
    files: &mut Files,
    program: &str,
    remembered: bool,
) -> Result<(), Error> {
    if !valid_voice_program(program) {
        return Err(Error::Refused(
            "a program name is 1 to 256 bytes without control characters".into(),
        ));
    }
    let programs = &mut files.voice_programs;
    if !remembered {
        programs.remove(program);
        return Ok(());
    }
    if !programs.contains(program) && programs.len() >= VOICE_PROGRAMS_LIMIT {
        return Err(Error::LimitsExceeded(format!(
            "at most {VOICE_PROGRAMS_LIMIT} programs are remembered"
        )));
    }
    programs.insert(program.to_owned());
    Ok(())
}

/// What `now` plays once control `name` (or the depth alias) is `value`.
///
/// # Errors
///
/// [`Error::Refused`] in Original sound, and for an unknown control or a
/// value outside its range.
pub fn tuned(now: &Playing, name: &str, value: f64) -> Result<Profile, Error> {
    check_tunable(now, "nothing to adjust")?;
    let controls = if name == DEPTH {
        depth_controls(value).ok_or_else(|| {
            Error::Refused("depth is 0 (off), 1 (Suave), 2 (Natural) or 3 (Intensa)".into())
        })?
    } else {
        let value = control_value(name, value).ok_or_else(|| {
            Error::Refused(format!(
                "unknown parameter or value outside its finite range: '{name}'"
            ))
        })?;
        HashMap::from([(name.to_string(), value)])
    };
    let mut played = now.profile.clone();
    played.params.extend(controls);
    Ok(played)
}

/// Set each control of `controls` in order (`depth` included) on the
/// device in use; an angle loads its graph again. A point of the equalizer
/// set makes the curve the person's own, which the device keeps (see
/// [`Curve::Custom`]).
///
/// # Errors
///
/// Those of [`in_use`] and [`tuned`].
pub fn set_controls(
    files: &mut Files,
    profiles: &Profiles,
    runtime: Option<&Entries>,
    controls: &[(&str, f64)],
) -> Result<(), Error> {
    let mut now = in_use(files, profiles, runtime)?;
    for (name, value) in controls {
        now.profile = tuned(&now, name, *value)?;
    }
    remember(files, profiles, &now.key, &now.profile, now.chosen)?;
    let shaped = controls
        .iter()
        .any(|(name, _)| POINT_CONTROLS.as_flattened().contains(name));
    if shaped {
        let mut curve = curve_of(&now.profile.params);
        // A voicing the person did not change is the profile's or the headphone
        // correction's, not the curve's.
        if files
            .adjustments
            .get(&now.key)
            .is_none_or(|entry| !entry.changes.contains_key(VOICE))
        {
            curve.remove(VOICE);
        }
        files.adjustments.keep_curve(&now.key, curve);
    }
    Ok(())
}

/// A curve of the equalizer a device can play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    /// The points and the headphone voicing of the profile it plays.
    Standard,
    /// Every point at 0 dB, where it starts, with the profile's voicing.
    Flat,
    /// The points the person last shaped on it.
    Custom,
}

/// The equalizer points of `params`, by control, and the share of the
/// headphone voicing that plays with them.
pub fn curve_of(params: &HashMap<String, f64>) -> BTreeMap<String, f64> {
    POINT_CONTROLS
        .as_flattened()
        .iter()
        .chain([&VOICE])
        .filter_map(|name| Some(((*name).to_string(), *params.get(*name)?)))
        .collect()
}

/// The person's curve `custom` over `standard`: a control a stored curve
/// lacks, as one migrated from the six bands does, plays the standard's. The
/// voicing plays no more than in the standard, which a headphone correction
/// leaves without one.
pub fn custom_over(
    standard: &BTreeMap<String, f64>,
    custom: &BTreeMap<String, f64>,
) -> BTreeMap<String, f64> {
    let mut curve = standard.clone();
    curve.extend(custom.iter().map(|(name, value)| (name.clone(), *value)));
    if let (Some(voice), Some(most)) = (curve.get_mut(VOICE), standard.get(VOICE)) {
        *voice = voice.min(*most);
    }
    curve
}

/// The device in use plays the equalizer curve `curve`; the person's own
/// stays kept whichever plays.
///
/// # Errors
///
/// Those of [`in_use`] and [`tuned`]; [`Error::Refused`] for
/// [`Curve::Custom`] on a device without one.
pub fn set_curve(
    files: &mut Files,
    profiles: &Profiles,
    runtime: Option<&Entries>,
    curve: Curve,
) -> Result<(), Error> {
    let mut now = in_use(files, profiles, runtime)?;
    let base = profiles
        .get(&now.profile.name)
        .ok_or_else(|| Error::Failed(format!("profile '{}' is gone", now.profile.name)))?;
    let adjusted = files.adjustments.get(&now.key);
    let corrections = adjusted
        .map(|entry| entry.corrections.clone())
        .unwrap_or_default();
    let standard = curve_of(&with_defaults(&corrected_base(base, &corrections).params));
    let points = match curve {
        Curve::Standard => standard,
        Curve::Flat => {
            let mut flat = curve_of(&with_defaults(&HashMap::new()));
            flat.extend(standard.get(VOICE).map(|voice| (VOICE.to_string(), *voice)));
            flat
        }
        Curve::Custom => {
            let custom = adjusted
                .map(|entry| &entry.custom_curve)
                .filter(|points| !points.is_empty())
                .ok_or_else(|| {
                    Error::Refused("the device in use has no curve of the person's own".into())
                })?;
            custom_over(&standard, custom)
        }
    };
    for (name, value) in &points {
        now.profile = tuned(&now, name, *value)?;
    }
    remember(files, profiles, &now.key, &now.profile, now.chosen)
}

/// Head model `id`, with its impulse responses built: a SOFA file stored
/// before the grid has them built now (see [`heads::ensure_sets`]), which
/// blocks while they build.
///
/// # Errors
///
/// [`Error::Refused`] for an id that names no model; those of
/// [`heads::ensure_sets`].
pub fn head_model(id: &str) -> Result<HeadModel, Error> {
    let model = HeadModel::from_id(id).ok_or_else(|| {
        Error::Refused(format!(
            "a head model is \"Neumann KU100\", \"KEMAR\" or a SOFA file loaded, not '{id}'"
        ))
    })?;
    if let HeadModel::Own { sofa } = &model {
        heads::ensure_sets(&sofa.sha256)?;
    }
    Ok(model)
}

/// Play head model `model` (see [`head_model`]) on the device in use; its
/// graph loads again.
///
/// # Errors
///
/// Those of [`in_use`], and [`Error::Refused`] in Original sound.
pub fn set_head_model(
    files: &mut Files,
    profiles: &Profiles,
    runtime: Option<&Entries>,
    model: HeadModel,
) -> Result<(), Error> {
    let now = in_use(files, profiles, runtime)?;
    check_tunable(&now, "nothing to adjust")?;
    let mut played = now.profile;
    played.hrtf.model = model;
    remember(files, profiles, &now.key, &played, now.chosen)
}

/// Play profile `name` on the device in use, as the person's choice.
///
/// # Errors
///
/// Those of [`in_use`], and [`Error::Refused`] for a profile that is not
/// there and on an output of more than two channels.
pub fn apply_profile(
    files: &mut Files,
    profiles: &Profiles,
    runtime: Option<&Entries>,
    name: &str,
) -> Result<(), Error> {
    let now = in_use(files, profiles, runtime)?;
    check_stereo(&now)?;
    let mut played = profiles
        .get(name)
        .cloned()
        .ok_or_else(|| Error::Refused(format!("no such profile '{name}'")))?;
    played.params = with_defaults(&played.params);
    // Played as the device's corrections have it: its curve is no change.
    let played = corrected_base(&played, &corrections_of(files, &now.key));
    remember(files, profiles, &now.key, &played, true)
}

/// The device in use plays what Automatic picks, without the controls
/// changed on it.
///
/// # Errors
///
/// Those of [`in_use`], and [`Error::Failed`] while `processing.lua` names
/// no pick, or names one that is gone.
pub fn use_automatic(
    files: &mut Files,
    profiles: &Profiles,
    runtime: Option<&Entries>,
) -> Result<(), Error> {
    let now = in_use(files, profiles, runtime)?;
    let listening = runtime.and_then(Listening::told);
    let automatic = listening.and_then(|told| told.automatic).ok_or_else(|| {
        Error::Failed(
            "BigSound's WirePlumber script has not picked a profile for the device in use; \
             is its configuration loaded?"
                .into(),
        )
    })?;
    let mut played = profiles
        .get(&automatic)
        .cloned()
        .ok_or_else(|| Error::Failed(format!("profile '{automatic}' is gone")))?;
    played.params = with_defaults(&played.params);
    let played = corrected_base(&played, &corrections_of(files, &now.key));
    remember(files, profiles, &now.key, &played, false)
}

/// Change the corrections of device `device`, or of the device in use when
/// `None`, as `change` does. Returns the device's key.
///
/// # Errors
///
/// Those of [`in_use`] without `device`, and of `change`;
/// [`Error::Refused`] for a device that is neither in use nor remembered,
/// for a correction left playing on a device in Original sound, which
/// plays none (one Automatic does not know takes it as a headphone), and
/// for a hearing adjustment out of its ranges (see
/// [`Hearing::valid`]); then nothing changes.
pub fn correct(
    files: &mut Files,
    profiles: &Profiles,
    runtime: Option<&Entries>,
    device: Option<&str>,
    change: impl FnOnce(&mut Corrections) -> Result<(), Error>,
) -> Result<String, Error> {
    let (key, mut now) = match device {
        None => {
            let now = in_use(files, profiles, runtime)?;
            (now.key.clone(), Some(now))
        }
        Some(device) => {
            let now = in_use(files, profiles, runtime).ok();
            (device.to_string(), now.filter(|now| now.key == device))
        }
    };
    let mut corrections = files
        .adjustments
        .get(&key)
        .map(|entry| entry.corrections.clone())
        .unwrap_or_default();
    change(&mut corrections)?;
    // Never stored where the reader would drop it, test included.
    if corrections
        .hearing
        .as_ref()
        .is_some_and(|hearing| !hearing.valid())
    {
        return Err(Error::Refused(
            "the hearing adjustment is out of its range".into(),
        ));
    }
    if let Some(now) = &mut now {
        if corrections.channels().is_some() {
            if unknown_original(now, runtime) {
                take_for_headphone(files, profiles, now)?;
            }
            check_tunable(now, "no correction")?;
        }
        // What it plays there is not what its entry chose.
        if !now.multichannel {
            remember(files, profiles, &now.key, &now.profile, now.chosen)?;
        }
    }
    if files.adjustments.get(&key).is_none() {
        if corrections.is_empty() {
            return Ok(key);
        }
        return Err(Error::Refused(format!(
            "'{}' is neither the output in use nor one BigSound remembers; play sound \
             through it and run this again",
            crate::state::printable(&key)
        )));
    }
    files.adjustments.correct(&key, corrections);
    Ok(key)
}

/// The key of the device in use and the entry it plays while the hearing
/// test plays its tones: every module neutral, as in Original sound, at the
/// angle and with the head model `model` it plays, so its graph stays
/// loaded; no correction, so each tone reaches one ear as the headphones
/// play it, whatever correction file they keep or change to later.
///
/// # Errors
///
/// Those of [`in_use`]; [`Error::Refused`] in Original sound, which plays no
/// correction, but on an output Automatic does not know, whose tones play
/// with no graph.
pub fn hearing_test_entry(
    files: &Files,
    profiles: &Profiles,
    runtime: Option<&Entries>,
    model: Option<HeadModel>,
) -> Result<(String, serde_json::Value), Error> {
    let now = in_use(files, profiles, runtime)?;
    // An output Automatic does not know plays the tones as it is, with no
    // graph; the adjustment, once taken, answers that it is a headphone.
    if unknown_original(&now, runtime) {
        let entry = choice_entry(
            ORIGINAL,
            false,
            &now.profile.hrtf.model,
            &now.profile.params,
            &Corrections::default(),
        );
        return Ok((entry_key(&now.key), entry));
    }
    check_tunable(&now, "no correction")?;
    let mut controls = with_defaults(&original_profile().params);
    for name in [AZIMUTH, ELEVATION] {
        controls.insert(name.to_string(), now.profile.params[name]);
    }
    let model = model.unwrap_or_else(|| now.profile.hrtf.model.clone());
    let entry = choice_entry(
        &now.profile.name,
        now.chosen,
        &model,
        &controls,
        &Corrections::default(),
    );
    Ok((entry_key(&now.key), entry))
}

/// The headphone correction `corrections` hold.
///
/// # Errors
///
/// [`Error::Refused`] when they hold none.
pub fn headphone_of(corrections: &mut Corrections) -> Result<&mut Headphone, Error> {
    corrections
        .headphone
        .as_mut()
        .ok_or_else(|| Error::Refused("there is no headphone correction; import one first".into()))
}

/// The hearing correction of `corrections`, refused when there is none.
///
/// # Errors
///
/// [`Error::Refused`] when the hearing test has not run on the output.
pub fn hearing_of(corrections: &mut Corrections) -> Result<&mut Hearing, Error> {
    corrections
        .hearing
        .as_mut()
        .ok_or_else(|| Error::Refused("there is no hearing adjustment; take the test first".into()))
}

/// Record what the person said of output `device`.
///
/// # Errors
///
/// [`Error::Refused`] for a name that is no output's.
pub fn answer(
    files: &mut Files,
    device: &str,
    answer: impl FnOnce(&mut Output),
) -> Result<(), Error> {
    if !valid_output_name(device) {
        return Err(Error::Refused(
            "an output name is 1 to 256 bytes without control characters".into(),
        ));
    }
    let mut output = files.adjustments.output(device);
    answer(&mut output);
    files.adjustments.set_output(output);
    Ok(())
}

/// Play on `outputs`, by `node.name`, at once; on the output in use alone
/// for an empty list.
///
/// # Errors
///
/// [`Error::Refused`] for one output, a name repeated or one no output
/// can have; [`Error::LimitsExceeded`] past [`TOGETHER_LIMIT`].
pub fn play_together(files: &mut Files, outputs: &[String]) -> Result<(), Error> {
    if outputs.len() == 1 {
        return Err(Error::Refused(
            "name two outputs or more, or none to play on the output in use alone".into(),
        ));
    }
    if outputs.len() > TOGETHER_LIMIT {
        return Err(Error::LimitsExceeded(format!(
            "at most {TOGETHER_LIMIT} outputs play at once"
        )));
    }
    for (i, name) in outputs.iter().enumerate() {
        if !valid_output_name(name) {
            return Err(Error::Refused(
                "an output name is 1 to 256 bytes without control characters".into(),
            ));
        }
        if outputs[..i].contains(name) {
            return Err(Error::Refused(format!("'{name}' is named twice")));
        }
    }
    files.adjustments.multi_output.outputs = outputs.to_vec();
    Ok(())
}

/// Play the outputs other than the one in use `ms` later, earlier when
/// negative, than they would in time.
///
/// # Errors
///
/// [`Error::Refused`] outside [`SYNC_MS`].
pub fn set_sync(files: &mut Files, ms: i32) -> Result<(), Error> {
    if !SYNC_MS.contains(&ms) {
        return Err(Error::Refused(format!(
            "the sync moves {} to {} ms",
            SYNC_MS.start(),
            SYNC_MS.end()
        )));
    }
    files.adjustments.multi_output.sync_ms = ms;
    Ok(())
}

/// User preset `name` and its file, or why there is none.
fn preset(profiles: &Profiles, name: &str) -> Result<(Profile, PathBuf), Error> {
    match profiles.get(name) {
        Some(
            profile @ Profile {
                preset: Some(path), ..
            },
        ) => Ok((profile.clone(), path.clone())),
        Some(_) => Err(Error::Refused(format!(
            "'{name}' is a bundled profile, not a user preset"
        ))),
        None => Err(Error::Refused(format!("no user preset '{name}'"))),
    }
}

/// A file for a new preset `name`, within the number kept.
fn new_preset(profiles: &Profiles, name: &str) -> Result<PathBuf, Error> {
    let presets = profiles.values().filter(|profile| profile.preset.is_some());
    if presets.count() >= PRESETS_LIMIT {
        return Err(Error::LimitsExceeded(format!(
            "at most {PRESETS_LIMIT} presets are kept"
        )));
    }
    let dir = user_profiles_dir();
    new_preset_path(&dir, name)
        .map_err(|e| Error::Failed(format!("listing {}: {e}", dir.display())))
}

/// Write `profile` as a user preset at `path`.
fn save_preset(files: &mut Files, profile: &Profile, path: &Path) -> Result<(), Error> {
    let json = serde_json::to_string_pretty(profile).map_err(|e| Error::Failed(e.to_string()))?;
    files.save_preset(path, &json)
}

/// The controls and head model the device in use plays, as a preset named
/// `name` whose base is the target of the profile in use, else of
/// Automatic's pick.
fn snapshot(
    now: &Playing,
    profiles: &Profiles,
    runtime: Option<&Entries>,
    name: &str,
) -> Result<Profile, Error> {
    check_tunable(now, "no settings to save")?;
    let automatic = runtime
        .and_then(Listening::told)
        .and_then(|told| told.automatic);
    let base = [Some(now.profile.name.as_str()), automatic.as_deref()]
        .into_iter()
        .flatten()
        .find_map(|name| profiles.get(name)?.base)
        .ok_or_else(|| Error::Failed("the profile in use names no target to save".into()))?;
    Ok(Profile {
        name: name.to_string(),
        description: "User-saved profile".to_string(),
        base: Some(base),
        params: now.profile.params.clone(),
        hrtf: Hrtf {
            model: now.profile.hrtf.model.clone(),
        },
        version: PROFILE_VERSION,
        preset: None,
        own: true,
    })
}

/// Save the settings in use as user preset `name`, over the preset of that
/// name if there is one.
///
/// # Errors
///
/// [`Error::Refused`] for a name a preset cannot take, a bundled profile's
/// name and in Original sound; those of [`in_use`]; the limit of presets
/// kept; and writing the file.
pub fn save_profile(
    files: &mut Files,
    profiles: &Profiles,
    runtime: Option<&Entries>,
    name: &str,
) -> Result<(), Error> {
    check_preset_name(name)?;
    let now = in_use(files, profiles, runtime)?;
    let path = if profiles.contains_key(name) {
        preset(profiles, name)?.1
    } else {
        new_preset(profiles, name)?
    };
    let profile = snapshot(&now, profiles, runtime, name)?;
    save_preset(files, &profile, &path)
}

/// Rename user preset `old` in its own file; the devices that play it
/// follow.
///
/// # Errors
///
/// [`Error::Refused`] for a name a preset cannot take, one a profile has,
/// and an `old` that is no user preset; writing the file.
pub fn rename_profile(
    files: &mut Files,
    profiles: &Profiles,
    old: &str,
    new: &str,
) -> Result<(), Error> {
    check_preset_name(new)?;
    let (mut profile, path) = preset(profiles, old)?;
    if old == new {
        return Ok(());
    }
    if profiles.contains_key(new) {
        return Err(Error::Refused(format!("a profile named '{new}' exists")));
    }
    profile.name = new.to_string();
    save_preset(files, &profile, &path)?;
    files.adjustments.rename_profile(old, new);
    Ok(())
}

/// The profile preset file `json` brings, for [`import_profile`]. A SOFA
/// file the preset carries is stored and its sets built (see
/// [`heads::add`]), which blocks while they build; one it only names must
/// be stored here.
///
/// # Errors
///
/// [`Error::Refused`] when `json` is no preset (see [`parse_preset`]) or
/// names a SOFA file neither in it nor stored here; those of
/// [`heads::add`].
pub fn imported_profile(json: &str) -> Result<Profile, Error> {
    let (mut profile, sofa_file) = parse_preset(json).map_err(Error::Refused)?;
    if let HeadModel::Own { sofa } = &profile.hrtf.model {
        let stored = match sofa_file {
            Some(bytes) => heads::add(&sofa.name, &bytes)?,
            None => heads::find(&sofa.sha256).ok_or_else(|| {
                Error::Refused(format!(
                    "the SOFA file '{}' is neither in the preset nor on this computer",
                    sofa.name
                ))
            })?,
        };
        profile.hrtf.model = HeadModel::Own { sofa: stored };
    }
    Ok(profile)
}

/// Add `profile` (see [`imported_profile`]) as a user preset, under its
/// name or the first free `name (2)`, `name (3)`...; the name it took.
///
/// # Errors
///
/// The limit of presets kept, and writing the file.
pub fn import_profile(
    files: &mut Files,
    profiles: &Profiles,
    mut profile: Profile,
) -> Result<String, Error> {
    profile.name = unique_name(&profile.name, |name| profiles.contains_key(name));
    let path = new_preset(profiles, &profile.name)?;
    save_preset(files, &profile, &path)?;
    Ok(profile.name)
}

/// Remove user preset `name`. Each device that plays it, in use or
/// remembered, first takes what [`after_deleting`] picks, in the same change.
///
/// # Errors
///
/// [`Error::Refused`] for a name that is no user preset; removing the file.
pub fn delete_profile(
    files: &mut Files,
    profiles: &Profiles,
    runtime: Option<&Entries>,
    name: &str,
) -> Result<(), Error> {
    let (preset, path) = preset(profiles, name)?;
    let listening = runtime.and_then(Listening::told);
    let now = playing_now(files, profiles, listening.as_ref())
        .filter(|now| now.profile.name == name)
        .map(|now| now.key);
    // Oldest first and the one in use last: each remembered goes to the front.
    let mut playing: Vec<(String, &str)> = files
        .adjustments
        .devices()
        .iter()
        .rev()
        .filter(|entry| entry.profile == name && now.as_ref() != Some(&entry.device))
        .map(|entry| (entry.device.clone(), ""))
        .collect();
    if let Some(key) = now {
        let automatic = listening
            .as_ref()
            .and_then(|told| told.automatic.as_deref());
        playing.push((key, automatic.unwrap_or("")));
    }
    for (key, automatic) in playing {
        let (mut next, chosen) = after_deleting(profiles, &preset, automatic)
            .ok_or_else(|| Error::Failed("no profile is left to play instead".into()))?;
        next.params = with_defaults(&next.params);
        let next = corrected_base(&next, &corrections_of(files, &key));
        remember(files, profiles, &key, &next, chosen)?;
    }
    files.remove_preset(&path)
}

/// The preset file of profile `name`, its SOFA file included.
///
/// # Errors
///
/// [`Error::Refused`] for a profile that is not there; reading its SOFA
/// file.
pub fn export_profile(profiles: &Profiles, name: &str) -> Result<String, Error> {
    let profile = profiles
        .get(name)
        .ok_or_else(|| Error::Refused(format!("no such profile '{name}'")))?;
    preset_text(profile)
}

/// The preset file of the settings in use, named `preset_name`, its SOFA
/// file included.
///
/// # Errors
///
/// [`Error::Refused`] for a name a preset cannot take and in Original sound;
/// those of [`in_use`]; reading the SOFA file.
pub fn export_current(
    files: &Files,
    profiles: &Profiles,
    runtime: Option<&Entries>,
    preset_name: &str,
) -> Result<String, Error> {
    check_preset_name(preset_name)?;
    let now = in_use(files, profiles, runtime)?;
    preset_text(&snapshot(&now, profiles, runtime, preset_name)?)
}

/// The preset file of `profile`, with the SOFA file of its head model.
fn preset_text(profile: &Profile) -> Result<String, Error> {
    let sofa_file = match &profile.hrtf.model {
        HeadModel::Own { sofa } => {
            let opened = heads::open(&sofa.sha256);
            let bytes = opened.and_then(|file| {
                big_os_kit::file_io::read_bounded_from(file, heads::FILE_LIMIT as u64)
                    .map_err(Into::into)
            });
            Some(bytes.map_err(|e| {
                Error::Failed(format!(
                    "the file of head model {} cannot be read, import it again or choose \
                         another: {e}",
                    sofa.name
                ))
            })?)
        }
        HeadModel::Bundled(_) => None,
    };
    preset_file(profile, sofa_file.as_deref()).map_err(|e| Error::Failed(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adjustments::Adjustments;
    use crate::correction::{Filter, FilterKind};

    const KEY: &str = "alsa_output.pci::analog-output-headphones";

    fn headphone() -> Headphone {
        Headphone {
            name: "HD 600".into(),
            preamp_db: -6.2,
            filters: vec![Filter {
                kind: FilterKind::LowShelf,
                freq_hz: 105.0,
                q: 0.7,
                gain_db: 5.5,
            }],
            off: false,
        }
    }

    fn runtime() -> Entries {
        let listening =
            serde_json::json!({ "key": KEY, "automatic": "Headphones", "graph": "chain" });
        [(
            crate::metadata::LISTENING.to_string(),
            listening.to_string(),
        )]
        .into()
    }

    fn import(
        files: &mut Files,
        device: Option<&str>,
        headphone: Option<Headphone>,
    ) -> Result<String, Error> {
        let profiles = crate::profiles::bundled_profiles();
        correct(files, &profiles, Some(&runtime()), device, |corrections| {
            corrections.headphone = headphone;
            Ok(())
        })
    }

    /// A curve of the person's own kept from the six bands names the points'
    /// gains (oracle: the six bands' RBJ curve at each point, computed
    /// apart); played after Flat, their frequencies and widths play the
    /// profile's again.
    #[test]
    fn migrated_custom_fills_from_standard() {
        let profiles = crate::profiles::bundled_profiles();
        let runtime = runtime();
        let old = format!(
            r#"{{"version": 3, "devices": [{{"device": "{KEY}",
            "profile": "Headphones", "changes": {{"bigeq:6k": 1.5}}}}]}}"#
        );
        let adjustments = Adjustments::parse(old.as_bytes()).unwrap();
        let mut files = Files::changed_to((true, adjustments.clone()), (true, adjustments));
        let gain = |files: &Files, point: &str| {
            in_use(files, &profiles, Some(&runtime))
                .unwrap()
                .profile
                .params[point]
        };
        set_curve(&mut files, &profiles, Some(&runtime), Curve::Flat).unwrap();
        assert_eq!(gain(&files, "bigeq:10_gain"), 0.0);
        assert_eq!(gain(&files, VOICE), 1.0);
        set_curve(&mut files, &profiles, Some(&runtime), Curve::Custom).unwrap();
        assert_eq!(gain(&files, "bigeq:10_gain"), 2.0);
        assert_eq!(gain(&files, "bigeq:3_gain"), -1.2);
        assert_eq!(gain(&files, "bigeq:3_q"), 1.4);
        // The curve holds what the voicing plays: one of the two at a time.
        assert_eq!(gain(&files, VOICE), 0.0);
        set_curve(&mut files, &profiles, Some(&runtime), Curve::Standard).unwrap();
        assert_eq!(gain(&files, "bigeq:3_gain"), 0.0);
        assert_eq!(gain(&files, VOICE), 1.0);
    }

    /// A headphone correction tried and taken off gives back what played: a
    /// curve that holds the voicing plays without it, and one shaped over the
    /// correction plays with the profile's.
    #[test]
    fn curve_survives_a_correction_tried() {
        let profiles = crate::profiles::bundled_profiles();
        let runtime = runtime();
        let played = |files: &Files| {
            let params = in_use(files, &profiles, Some(&runtime))
                .unwrap()
                .profile
                .params;
            (params["bigeq:3_gain"], params[VOICE])
        };
        let set = |files: &mut Files, control: &str, value: f64| {
            set_controls(files, &profiles, Some(&runtime), &[(control, value)]).unwrap();
        };
        let choose = |files: &mut Files, curve: Curve| {
            set_curve(files, &profiles, Some(&runtime), curve).unwrap();
        };
        let old = format!(
            r#"{{"version": 3, "devices": [{{"device": "{KEY}",
            "profile": "Headphones", "changes": {{"bigeq:6k": 1.5}}}}]}}"#
        );
        let migrated = || {
            let adjustments = Adjustments::parse(old.as_bytes()).unwrap();
            Files::changed_to((true, adjustments.clone()), (true, adjustments))
        };
        let mut files = migrated();
        import(&mut files, None, Some(headphone())).unwrap();
        set(&mut files, "bigbass:mix", 0.2);
        import(&mut files, None, None).unwrap();
        assert_eq!(played(&files), (-1.2, 0.0));

        // A voicing the person turns on over the correction plays.
        import(&mut files, None, Some(headphone())).unwrap();
        set(&mut files, VOICE, 0.5);
        assert_eq!(played(&files).1, 0.5);
        set(&mut files, VOICE, 0.0);
        import(&mut files, None, None).unwrap();

        choose(&mut files, Curve::Standard);
        import(&mut files, None, Some(headphone())).unwrap();
        choose(&mut files, Curve::Custom);
        import(&mut files, None, None).unwrap();
        assert_eq!(played(&files), (-1.2, 0.0));

        let empty = (true, Adjustments::default());
        let mut files = Files::changed_to(empty.clone(), empty);
        import(&mut files, None, Some(headphone())).unwrap();
        set(&mut files, "bigeq:3_gain", 2.0);
        assert_eq!(played(&files), (2.0, 0.0));
        import(&mut files, None, None).unwrap();
        assert_eq!(played(&files), (2.0, 1.0));
        choose(&mut files, Curve::Standard);
        choose(&mut files, Curve::Custom);
        assert_eq!(played(&files), (2.0, 1.0));

        // Shaped on a profile without a voicing, then played on Headphones.
        let apply = |files: &mut Files, name: &str| {
            apply_profile(files, &profiles, Some(&runtime), name).unwrap();
        };
        apply(&mut files, "Studio Reference");
        set(&mut files, "bigeq:3_gain", -2.0);
        apply(&mut files, "Headphones");
        choose(&mut files, Curve::Custom);
        assert_eq!(played(&files), (-2.0, 1.0));

        // An old curve put by does not speak for a new one.
        let mut files = migrated();
        choose(&mut files, Curve::Standard);
        import(&mut files, None, Some(headphone())).unwrap();
        set(&mut files, "bigeq:3_gain", 2.0);
        import(&mut files, None, None).unwrap();
        assert_eq!(played(&files), (2.0, 1.0));

        // Turned off before the correction and again over it.
        let empty = (true, Adjustments::default());
        let mut files = Files::changed_to(empty.clone(), empty);
        set(&mut files, "bigeq:3_gain", 2.0);
        set(&mut files, VOICE, 0.0);
        import(&mut files, None, Some(headphone())).unwrap();
        set(&mut files, VOICE, 0.5);
        set(&mut files, VOICE, 0.0);
        import(&mut files, None, None).unwrap();
        assert_eq!(played(&files), (2.0, 0.0));
    }

    /// Importing on the device in use remembers it with the correction and
    /// turns its profile's curve and voicing off; turned off or removed,
    /// they play again.
    #[test]
    fn correction_follows_the_device_in_use() {
        // A curve of the profile's own, as a preset saved with one holds.
        let mut profiles = crate::profiles::bundled_profiles();
        let headphones = profiles.get_mut("Headphones").unwrap();
        headphones.params.insert("bigeq:3_gain".to_string(), -1.2);
        let runtime = runtime();
        let empty = (true, Adjustments::default());
        let mut files = Files::changed_to(empty.clone(), empty);
        let curve = |files: &Files| {
            let params = in_use(files, &profiles, Some(&runtime))
                .unwrap()
                .profile
                .params;
            (params["bigeq:3_gain"], params[crate::controls::VOICE])
        };
        assert_eq!(curve(&files), (-1.2, 1.0));
        assert_eq!(import(&mut files, None, Some(headphone())).unwrap(), KEY);
        let entry = files.adjustments.get(KEY).unwrap();
        assert_eq!(entry.corrections.headphone, Some(headphone()));
        assert!(entry.changes.is_empty());
        assert_eq!(curve(&files), (0.0, 0.0));
        // Choosing the profile again keeps its curve and voicing off.
        apply_profile(&mut files, &profiles, Some(&runtime), "Headphones").unwrap();
        assert!(files.adjustments.get(KEY).unwrap().changes.is_empty());
        assert_eq!(curve(&files), (0.0, 0.0));
        let switch = |files: &mut Files, on: bool| {
            correct(files, &profiles, Some(&runtime), None, |corrections| {
                headphone_of(corrections)?.off = !on;
                Ok(())
            })
        };
        switch(&mut files, false).unwrap();
        assert_eq!(curve(&files), (-1.2, 1.0));
        switch(&mut files, true).unwrap();
        assert_eq!(curve(&files), (0.0, 0.0));
        import(&mut files, Some(KEY), None).unwrap();
        assert!(files.adjustments.get(KEY).unwrap().corrections.is_empty());
        assert_eq!(curve(&files), (-1.2, 1.0));
        assert!(matches!(switch(&mut files, true), Err(Error::Refused(_))));
        // A device neither in use nor remembered has nothing to correct.
        let other = import(&mut files, Some("bluez_output.AA"), Some(headphone()));
        assert!(matches!(other, Err(Error::Refused(_))));
        // Original sound plays no correction.
        apply_profile(&mut files, &profiles, Some(&runtime), ORIGINAL).unwrap();
        let original = import(&mut files, None, Some(headphone()));
        assert!(matches!(original, Err(Error::Refused(_))));
    }

    /// Guards: persisted data: a hearing adjustment out of its ranges, which
    /// the reader would drop, is never stored; removing one is.
    #[test]
    fn hearing_out_of_range_refused() {
        let profiles = crate::profiles::bundled_profiles();
        let runtime = runtime();
        let empty = (true, Adjustments::default());
        let mut files = Files::changed_to(empty.clone(), empty);
        let mut hearing = crate::correction::Hearing::tested(
            [[-60.0; 6]; 2].map(|ear| ear.map(crate::correction::Answer::Heard)),
            crate::correction::Taken::default(),
        );
        correct(&mut files, &profiles, Some(&runtime), None, |corrections| {
            corrections.hearing = Some(hearing.clone());
            Ok(())
        })
        .unwrap();
        hearing.offset_db[0][2] = 40.5;
        let refused = correct(&mut files, &profiles, Some(&runtime), None, |corrections| {
            corrections.hearing = Some(hearing.clone());
            Ok(())
        });
        assert!(matches!(refused, Err(Error::Refused(_))), "{refused:?}");
        let kept = &files.adjustments.get(KEY).unwrap().corrections;
        assert_eq!(kept.hearing.as_ref().unwrap().offset_db[0][2], 0.0);
        correct(&mut files, &profiles, Some(&runtime), None, |corrections| {
            corrections.hearing = None;
            Ok(())
        })
        .unwrap();
    }

    /// The tones of the hearing test play through a neutral chain at the
    /// device's angle, with no correction.
    #[test]
    fn hearing_test_plays_neutral_chain() {
        let profiles = crate::profiles::bundled_profiles();
        let runtime = runtime();
        let empty = (true, Adjustments::default());
        let mut files = Files::changed_to(empty.clone(), empty);
        set_controls(&mut files, &profiles, Some(&runtime), &[(AZIMUTH, 60.0)]).unwrap();
        correct(&mut files, &profiles, Some(&runtime), None, |corrections| {
            corrections.headphone = Some(headphone());
            corrections.hearing = Some(crate::correction::Hearing::tested(
                [[-60.0; 6], [-40.0, -60.0, -60.0, -60.0, -60.0, -60.0]]
                    .map(|ear| ear.map(crate::correction::Answer::Heard)),
                crate::correction::Taken::default(),
            ));
            Ok(())
        })
        .unwrap();
        let (key, entry) = hearing_test_entry(&files, &profiles, Some(&runtime), None).unwrap();
        assert_eq!(key, format!("device.{KEY}"));
        assert_eq!(entry["automatic"], "Headphones");
        assert_eq!(entry["azimuth"], 60.0);
        let params = &entry["params"];
        for (name, neutral) in [
            ("hrtf_l:Gain 1", 1.0),
            ("hrtf_l:Gain 2", 0.0),
            ("bigcross:amount", 0.0),
            ("bigbass:mix", 0.0),
            ("bigeq:3 gain", 0.0),
            ("bigloud:amount", 0.0),
            ("correction_l:preamp", 0.0),
            ("correction_r:1 gain", 0.0),
        ] {
            assert_eq!(params[name], neutral, "{name}");
        }
        assert!(params.get("correction_r:1 kind").is_none());
        apply_profile(&mut files, &profiles, Some(&runtime), ORIGINAL).unwrap();
        let original = hearing_test_entry(&files, &profiles, Some(&runtime), None);
        assert!(matches!(original, Err(Error::Refused(_))));
    }

    /// An output Automatic does not know plays the hearing test's tones as it
    /// is, and a correction taken on it answers that it is a headphone and
    /// plays on Headphones; Original sound the person chose stays refused.
    #[test]
    fn unknown_output_corrected_is_headphone() {
        const DAC: &str = "alsa_output.usb-Dac-00.analog-stereo::analog-output";
        let profiles = crate::profiles::bundled_profiles();
        let listening = serde_json::json!({ "key": DAC, "automatic": ORIGINAL, "unknown": true, "graph": "original" });
        let runtime: Entries = [(
            crate::metadata::LISTENING.to_string(),
            listening.to_string(),
        )]
        .into();
        let empty = (true, Adjustments::default());
        let mut files = Files::changed_to(empty.clone(), empty);
        let (key, entry) = hearing_test_entry(&files, &profiles, Some(&runtime), None).unwrap();
        assert_eq!(key, format!("device.{DAC}"));
        assert_eq!(entry["graph"], "original");
        assert_eq!(entry["automatic"], ORIGINAL);
        correct(&mut files, &profiles, Some(&runtime), None, |corrections| {
            corrections.headphone = Some(headphone());
            Ok(())
        })
        .unwrap();
        let said = files.adjustments.output(DAC);
        assert!(said.headphone && !said.speaker);
        let entry = files.adjustments.get(DAC).unwrap();
        assert_eq!(entry.profile, "Headphones");
        assert!(entry.corrections.headphone.is_some());
        // Chosen by the person, Original sound takes no correction.
        apply_profile(&mut files, &profiles, Some(&runtime), ORIGINAL).unwrap();
        let chosen = correct(&mut files, &profiles, Some(&runtime), None, |corrections| {
            corrections.headphone = Some(headphone());
            Ok(())
        });
        assert!(matches!(chosen, Err(Error::Refused(_))), "{chosen:?}");
    }

    /// An output of more than two channels plays Original sound whatever its
    /// entry says, refuses a profile and a control, and keeps the entry for
    /// when it is stereo again.
    #[test]
    fn multichannel_output_stays_original() {
        const RECEIVER: &str = "alsa_output.pci-0000_01_00.1.hdmi-surround::hdmi-output-0";
        let profiles = crate::profiles::bundled_profiles();
        let runtime = |multichannel: bool| -> Entries {
            let listening = serde_json::json!({ "key": RECEIVER, "automatic": "HDMI / TV",
                "multichannel": multichannel, "graph": "original" });
            [(
                crate::metadata::LISTENING.to_string(),
                listening.to_string(),
            )]
            .into()
        };
        let empty = (true, Adjustments::default());
        let mut files = Files::changed_to(empty.clone(), empty);
        apply_profile(&mut files, &profiles, Some(&runtime(false)), "BigSound").unwrap();
        let plays = |files: &Files, multichannel| {
            let now = in_use(files, &profiles, Some(&runtime(multichannel))).unwrap();
            (now.profile.name, now.chosen)
        };
        assert_eq!(plays(&files, true), (ORIGINAL.to_string(), false));
        let wide = runtime(true);
        for refused in [
            apply_profile(&mut files, &profiles, Some(&wide), "Headphones"),
            set_controls(&mut files, &profiles, Some(&wide), &[("bigbass:mix", 0.2)]),
        ] {
            assert!(matches!(refused, Err(Error::Refused(_))), "{refused:?}");
        }
        assert_eq!(plays(&files, false), ("BigSound".to_string(), true));
    }

    /// Every device remembered on a deleted preset takes what the one in use
    /// takes: the preset's target, or Automatic's pick without one, neither
    /// taken for the person's changes where a headphone correction plays.
    #[test]
    fn deleted_preset_leaves_every_device() {
        const DAC: &str = "alsa_output.usb-Dac-00.analog-stereo::analog-output";
        const STUDIO: &str = "alsa_output.studio";
        const CORRECTED: &str = "alsa_output.corrected";
        let scratch = tempfile::tempdir().unwrap();
        for (base, wanted) in [
            (Some(Target::Headphones), ("Headphones", Some(true))),
            (None, ("BigSound", Some(false))),
        ] {
            let path = scratch.path().join("99-user-mine.json");
            std::fs::write(&path, "{}").unwrap();
            let mut profiles = crate::profiles::bundled_profiles();
            let mine = Profile {
                name: "Mine".into(),
                base,
                preset: Some(path.clone()),
                ..profiles["Headphones"].clone()
            };
            profiles.insert("Mine".into(), mine);
            let mut adjustments = Adjustments::default();
            for (device, profile, corrected) in [
                (DAC, "Mine", None),
                (CORRECTED, "Mine", Some(headphone())),
                (STUDIO, "Studio Reference", None),
            ] {
                adjustments.remember(crate::adjustments::Adjustment {
                    device: device.into(),
                    profile: profile.into(),
                    chosen: Some(true),
                    corrections: Corrections {
                        headphone: corrected,
                        ..Default::default()
                    },
                    ..Default::default()
                });
            }
            let mut files = Files::changed_to((true, adjustments.clone()), (true, adjustments));
            delete_profile(&mut files, &profiles, Some(&runtime()), "Mine").unwrap();
            assert!(!path.exists());
            for device in [DAC, CORRECTED] {
                let entry = files.adjustments.get(device).unwrap();
                assert_eq!((entry.profile.as_str(), entry.chosen), wanted, "{device}");
                assert!(entry.changes.is_empty(), "{device}: {:?}", entry.changes);
            }
            let studio = files.adjustments.get(STUDIO).unwrap();
            assert_eq!(studio.profile, "Studio Reference");
            assert!(files.adjustments.get(KEY).is_none());
        }
    }

    /// Two outputs or more play at once, none plays the one in use alone;
    /// what the person cannot mean is refused and changes nothing.
    #[test]
    fn together_takes_two_or_more() {
        let empty = (true, Adjustments::default());
        let mut files = Files::changed_to(empty.clone(), empty);
        let names = |names: &[&str]| {
            names
                .iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>()
        };
        play_together(&mut files, &names(&["a", "b"])).unwrap();
        let many: Vec<String> = (0..=TOGETHER_LIMIT).map(|i| format!("sink{i}")).collect();
        for refused in [names(&["c"]), names(&["c", "c"]), names(&["c", ""]), many] {
            assert!(play_together(&mut files, &refused).is_err(), "{refused:?}");
        }
        for ms in [-201, 201] {
            assert!(
                matches!(set_sync(&mut files, ms), Err(Error::Refused(_))),
                "{ms}"
            );
        }
        set_sync(&mut files, -200).unwrap();
        let together = &files.adjustments.multi_output;
        assert_eq!(
            (together.outputs.clone(), together.sync_ms),
            (names(&["a", "b"]), -200)
        );
        play_together(&mut files, &[]).unwrap();
        assert!(files.adjustments.multi_output.outputs.is_empty());
    }
}
