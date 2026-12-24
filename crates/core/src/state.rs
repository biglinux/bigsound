//! What the command line and the window show: the person's state as the
//! files under `~/.config/bigsound` hold it, the device in use as
//! `processing.lua` tells of it in `listening`, and that device's node in
//! the graph. [`Reading`] is the part read from disk and PipeWire's
//! metadata, off any main loop; [`State::new`] puts it together with the
//! node, without I/O.

use crate::adjustments::MultiOutput;
use crate::change::{
    Playing, Profiles, curve_of, custom_over, in_use, playable, playing_now, tuned,
};
use crate::controls::{DEPTH, depth, with_defaults};
use crate::correction::{Headphone, Hearing};
use crate::head_model::{Bundled, HeadModel};
use crate::metadata::{
    CANCELER, CLEANING, Caps, Capturing, Entries, Hosted, Listening, ORIGINAL_GRAPH, choice_entry,
    entry_key, remembered_entry,
};
use crate::microphone_chains::{self, ChainView, Owner, SharedView};
use crate::microphone_leveling::{self, Leveling};
use crate::profiles::{Profile, Target, changes_from, corrected_base, load_profiles};
use crate::state_files::Files;
use crate::{Error, faults, heads};
use std::collections::{BTreeMap, HashMap};

/// What [`State`] is read from besides the graph.
#[derive(Debug)]
pub struct Reading {
    /// The files as they were read.
    pub files: Files,
    /// Every profile, bundled ones and user presets.
    pub profiles: Profiles,
    /// The entries of BigSound's runtime metadata; `None` while WirePlumber
    /// does not run BigSound's configuration.
    pub runtime: Option<Entries>,
    /// Labels of the plugin instances that failed (see [`faults::read`]).
    faults: Vec<String>,
    /// The SOFA files loaded, by name.
    sofas: Vec<heads::Sofa>,
    /// The head model the device in use's entry plays (see [`playable`]).
    played_model: Option<HeadModel>,
    /// The chain of each microphone `runtime` tells of, or why it could not
    /// be read; empty until [`Reading::read_microphone_app`].
    chains: Result<BTreeMap<String, ChainView>, String>,
    /// The microphone app's settings, or why they could not be read; `None`
    /// until [`Reading::read_microphone_app`].
    shared: Result<Option<SharedView>, String>,
    /// How the microphone app levels each microphone, by `node.name`, or
    /// why it could not be read; empty until
    /// [`Reading::read_microphone_app`].
    levels: Result<BTreeMap<String, Leveling>, String>,
}

impl Reading {
    /// The microphones that play every microphone's chain from an entry of
    /// their own, with the curve learned from the voice.
    pub fn learned_over_every(&self) -> Vec<Owner> {
        let chains = self.chains.iter().flatten();
        chains
            .filter(|(_, view)| !view.own && !view.mic_eq_learned.is_empty())
            .map(|(key, _)| Owner::Microphone(key.clone()))
            .collect()
    }

    /// Read the files, the profiles, the faults and the SOFA files loaded,
    /// with `runtime` as read from PipeWire.
    ///
    /// # Errors
    ///
    /// Those of [`Files::read`].
    pub fn read(runtime: Option<Entries>) -> Result<Self, Error> {
        let files = Files::read()?;
        let profiles = load_profiles();
        let listening = runtime.as_ref().and_then(Listening::told);
        let played_model = playing_now(&files, &profiles, listening.as_ref())
            .map(|now| playable(&now.profile.hrtf.model));
        Ok(Reading {
            files,
            profiles,
            runtime,
            faults: faults::dir()
                .map(|dir| faults::read(&dir))
                .unwrap_or_default(),
            sofas: heads::list(),
            played_model,
            chains: Ok(BTreeMap::new()),
            shared: Ok(None),
            levels: Ok(BTreeMap::new()),
        })
    }

    /// Read the microphone app's settings, the chain of each microphone
    /// `processing.lua` tells of in `capturing` and how the app levels each
    /// microphone, through the app's command line (see
    /// [`microphone_chains::show_shared`], [`microphone_chains::show`] and
    /// [`microphone_leveling::read`]). Blocks.
    pub fn read_microphone_app(&mut self) {
        let keys: Vec<String> = self
            .runtime
            .as_ref()
            .map(|runtime| Capturing::told(runtime).into_keys().collect())
            .unwrap_or_default();
        self.chains = microphone_chains::show(&keys).map_err(|e| e.to_string());
        self.shared = microphone_chains::show_shared()
            .map(Some)
            .map_err(|e| e.to_string());
        self.levels = microphone_leveling::read().map_err(|e| e.to_string());
    }

    /// What `processing.lua` tells of the default output; `None` while it
    /// is no device, or BigSound's configuration is not loaded.
    pub fn listening(&self) -> Option<Listening> {
        Listening::told(self.runtime.as_ref()?)
    }

    /// The entry of the device in use while the hearing test plays, by its
    /// [`entry_key`] (see [`crate::change::hearing_test_entry`]).
    ///
    /// # Errors
    ///
    /// Those of [`crate::change::hearing_test_entry`].
    pub fn hearing_test_entry(&self) -> Result<(String, String), Error> {
        let (key, entry) = crate::change::hearing_test_entry(
            &self.files,
            &self.profiles,
            self.runtime.as_ref(),
            self.played_model.clone(),
        )?;
        Ok((key, entry.to_string()))
    }

    /// The entry of the device in use in `bigsound-devices`, by its
    /// [`entry_key`], once each control of `controls` is set on it in
    /// order: what a slider being dragged publishes before the files
    /// change.
    ///
    /// # Errors
    ///
    /// Those of [`in_use`] and [`tuned`].
    pub fn tuned_entry(&self, controls: &[(&str, f64)]) -> Result<(String, String), Error> {
        self.entry_playing(controls, false)
    }

    /// The entry the files hold for the device in use, by its
    /// [`entry_key`], whatever it plays now: none for a device they do not
    /// remember, of which the mirror holds no entry either (see
    /// [`crate::metadata::entry_writes`]).
    ///
    /// # Errors
    ///
    /// Those of [`in_use`].
    pub fn held_entry(&self) -> Result<(String, Option<String>), Error> {
        let now = in_use(&self.files, &self.profiles, self.runtime.as_ref())?;
        let Some(remembered) = self.files.adjustments.get(&now.key) else {
            return Ok((entry_key(&now.key), None));
        };
        let playable = |model: &HeadModel| match &self.played_model {
            Some(played) if *model == now.profile.hrtf.model => played.clone(),
            _ => playable(model),
        };
        match remembered_entry(remembered, &self.profiles, &playable) {
            Some(entry) => Ok((entry_key(&now.key), Some(entry.to_string()))),
            // Its profile's file is gone: it plays Automatic's pick.
            None => self
                .entry_playing(&[], false)
                .map(|(key, entry)| (key, Some(entry))),
        }
    }

    /// The entry of the device in use as the files hold it, its hearing
    /// correction played level-matched without its bands, for a comparison
    /// (see [`crate::correction::Corrections::channels`]).
    ///
    /// # Errors
    ///
    /// Those of [`in_use`].
    pub fn compared_entry(&self) -> Result<(String, String), Error> {
        self.entry_playing(&[], true)
    }

    fn entry_playing(
        &self,
        controls: &[(&str, f64)],
        comparing: bool,
    ) -> Result<(String, String), Error> {
        let mut now: Playing = in_use(&self.files, &self.profiles, self.runtime.as_ref())?;
        for (name, value) in controls {
            now.profile = tuned(&now, name, *value)?;
        }
        let model = self
            .played_model
            .clone()
            .unwrap_or_else(|| now.profile.hrtf.model.clone());
        let mut corrections = self
            .files
            .adjustments
            .get(&now.key)
            .map(|entry| entry.corrections.clone())
            .unwrap_or_default();
        if let Some(hearing) = corrections.hearing.as_mut() {
            hearing.comparing = comparing;
        }
        let entry = choice_entry(
            &now.profile.name,
            now.chosen,
            &model,
            &with_defaults(&now.profile.params),
            &corrections,
        );
        Ok((entry_key(&now.key), entry.to_string()))
    }
}

/// What the graph says of the node of the device in use.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sink<'a> {
    /// `node.name`.
    pub name: &'a str,
    /// `device.api`: `alsa`, `bluez5`...
    pub api: Option<&'a str>,
    /// A stream plays on it.
    pub running: bool,
}

/// The name [`State::profile_changes`] gives a changed head model.
pub const HEAD_MODEL: &str = "head-model";

/// Everything the command line and the window show.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// Processing on.
    pub enabled: bool,
    /// The profile the device in use plays; BigSound without one. `original`
    /// is Original sound: `parameters` are then neutral.
    pub profile: String,
    /// The controls that differ from `profile`, as a headphone correction
    /// has it (see `crate::profiles::corrected_base`), and [`HEAD_MODEL`]
    /// when the head model does, in order.
    pub profile_changes: Vec<String>,
    /// The headphone correction of the device in use.
    pub headphone: Option<Headphone>,
    /// What the hearing test found on the device in use.
    pub hearing: Option<Hearing>,
    /// The person chose `profile`; `false` while it plays what Automatic
    /// picks.
    pub chosen: bool,
    /// What Automatic picks for the device in use, whatever the person
    /// chose; "" without a device or until `processing.lua` tells.
    pub auto_profile: String,
    /// Every profile, sorted: bundled ones and user presets.
    pub profiles: Vec<String>,
    /// The user presets, sorted.
    pub user_profiles: Vec<String>,
    /// `node.name` of the device in use, "" without one.
    pub device: String,
    /// Its `node.description`, without control characters.
    pub device_description: String,
    /// It is a Bluetooth device.
    pub device_bluetooth: bool,
    /// The key of the device in use: its `node.name`, `::` and its Route.
    pub device_key: String,
    /// Automatic plays Original sound on the device in use because no rule
    /// knows what it is.
    pub device_unknown: bool,
    /// The device in use has more than two channels: it plays Original sound
    /// and takes no other profile.
    pub device_multichannel: bool,
    /// The device in use is a headphone that plays 5.1 and 7.1 around the
    /// listener.
    pub device_surround: bool,
    /// BigSound asks whether the device in use is a speaker or a headphone:
    /// Automatic does not know it, and the person did not dismiss the
    /// question.
    pub asks_kind: bool,
    /// BigSound's graph runs on the device: processing is on, the device
    /// holds a graph and a stream plays on it.
    pub live: bool,
    /// WirePlumber runs BigSound's configuration: its metadata is there.
    pub configuration_loaded: bool,
    /// WirePlumber runs the scripts of an earlier BigSound (see
    /// [`crate::metadata::scripts_outdated`]).
    pub scripts_outdated: bool,
    /// Labels of the plugin instances that failed (see [`faults::read`]).
    pub faults: Vec<String>,
    /// The modules of `faults`.
    pub failed_modules: Vec<String>,
    /// The label of the failed plugin that keeps BigSound's graph out of
    /// the device in use until the person resets the faults.
    pub device_fault: Option<String>,
    /// What each ALSA microphone's converter holds, by its key, while the
    /// `microphone` switch is on.
    pub microphones: BTreeMap<String, Capturing>,
    /// Each microphone's chain by key, for the microphones of
    /// `microphones`, once read (see [`Reading::read_microphone_app`]).
    pub chains: BTreeMap<String, ChainView>,
    /// Why the chains could not be read.
    pub chains_error: Option<String>,
    /// The microphone app's settings, which every microphone without its
    /// own chain follows, once read (see [`Reading::read_microphone_app`]).
    pub shared: Option<SharedView>,
    /// Why the microphone app's settings could not be read.
    pub shared_error: Option<String>,
    /// How the microphone app levels each microphone it keeps a leveling
    /// for, by `node.name`, once read (see [`Reading::read_microphone_app`]).
    pub levels: BTreeMap<String, Leveling>,
    /// Why the levelings could not be read.
    pub levels_error: Option<String>,
    /// What `processing.lua` tells of the echo canceler; `None` before it
    /// tells.
    pub canceler: Option<Hosted>,
    /// What `processing.lua` tells of the Voice filter; `None` before it
    /// tells.
    pub voice_filter: Option<Hosted>,
    /// Whether the device's limiter is on, and its ceiling, held within what
    /// its graph holds (see [`Caps::limiter`]).
    pub limiter: bool,
    /// The ceiling in dB.
    pub ceiling_db: f64,
    /// Every control, and `depth`.
    pub parameters: HashMap<String, f64>,
    /// The equalizer points of `profile` as it comes, as a headphone
    /// correction has it, by control (see [`crate::change::Curve`]).
    pub standard_curve: BTreeMap<String, f64>,
    /// The points the person last shaped on the device in use, by control;
    /// empty until they do.
    pub custom_curve: BTreeMap<String, f64>,
    /// The HRTF head model, as `head-model` takes it.
    pub head_model: String,
    /// Every head model's id and name: the bundled ones, then the SOFA
    /// files loaded, by name.
    pub head_models: Vec<(String, String)>,
    /// The outputs the sound plays on at once, and the sync of the others.
    pub multi_output: MultiOutput,
}

/// Whether a device of PipeWire's `device.form-factor` `form` is worn on
/// the head: headphones, a headset, or a Bluetooth hands-free device,
/// which libspa-bluez5 calls `hands-free` or `handsfree`.
pub fn worn_on_head(form: &str) -> bool {
    matches!(form, "headphone" | "headset" | "hands-free" | "handsfree")
}

/// Strip C0 and C1 control characters: names other programs set reach the
/// terminal, where an escape sequence could rewrite what it shows.
pub fn printable(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

/// Every head model's id and name: the bundled ones, then the SOFA files
/// `sofas`.
fn head_models(sofas: &[heads::Sofa]) -> Vec<(String, String)> {
    Bundled::ALL
        .iter()
        .map(|model| (model.name().to_string(), model.name().to_string()))
        .chain(sofas.iter().map(|sofa| {
            let id = HeadModel::Own { sofa: sofa.clone() }.id();
            (id, printable(&sofa.name))
        }))
        .collect()
}

/// The id of what `model` plays: of the first model while its file is none of
/// the SOFA files `sofas`. The files keep it, under the name it was chosen by.
fn played_model(model: &HeadModel, sofas: &[heads::Sofa]) -> String {
    match model {
        HeadModel::Own { sofa } if !sofas.iter().any(|stored| stored.sha256 == sofa.sha256) => {
            HeadModel::default().id()
        }
        model => model.id(),
    }
}

/// The profile the device in use plays, with every control, and whether
/// the person chose it; the BigSound profile while no device is in use.
fn profile_in_use(
    files: &Files,
    profiles: &Profiles,
    listening: Option<&Listening>,
) -> Result<(Profile, bool), Error> {
    if let Some(now) = playing_now(files, profiles, listening) {
        return Ok((now.profile, now.chosen));
    }
    let bigsound = Target::Speakers.bundled_profile();
    let mut profile = profiles
        .get(bigsound)
        .cloned()
        .ok_or_else(|| Error::Failed(format!("not even the {bigsound} profile is installed")))?;
    profile.params = with_defaults(&profile.params);
    Ok((profile, false))
}

/// Every profile's name, then the user presets' names, each sorted.
fn profile_names(profiles: &Profiles) -> (Vec<String>, Vec<String>) {
    let mut names: Vec<String> = profiles.keys().cloned().collect();
    names.sort();
    let mut presets: Vec<String> = profiles
        .values()
        .filter(|profile| profile.preset.is_some())
        .map(|profile| profile.name.clone())
        .collect();
    presets.sort();
    (names, presets)
}

impl State {
    /// Whether a headphone correction or the hearing adjustment can play on
    /// the device in use: not in Original sound, except on an output
    /// Automatic does not know, which taking one makes a headphone.
    pub fn takes_corrections(&self) -> bool {
        self.profile != crate::profiles::ORIGINAL || (self.device_unknown && !self.chosen)
    }

    /// The state `reading` and `sink`, the node of the device in use, give.
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] when not even the BigSound profile is there.
    pub fn new(reading: &Reading, sink: Option<Sink<'_>>) -> Result<Self, Error> {
        let files = &reading.files;
        let profiles = &reading.profiles;
        let listening = reading.listening();
        let (profile, chosen) = profile_in_use(files, profiles, listening.as_ref())?;
        let adjusted = listening
            .as_ref()
            .and_then(|listening| files.adjustments.get(&listening.key));
        let corrections = adjusted
            .map(|entry| entry.corrections.clone())
            .unwrap_or_default();
        let standard_curve = profiles
            .get(&profile.name)
            .map(|base| curve_of(&with_defaults(&corrected_base(base, &corrections).params)))
            .unwrap_or_default();
        let custom_curve = adjusted
            .map(|entry| &entry.custom_curve)
            .filter(|points| !points.is_empty())
            .map(|points| custom_over(&standard_curve, points))
            .unwrap_or_default();
        let head_model = played_model(&profile.hrtf.model, &reading.sofas);
        let profile_changes = profiles
            .get(&profile.name)
            .map(|base| {
                let base = corrected_base(base, &corrections);
                let mut changes: Vec<String> =
                    changes_from(&profile.params, &base).into_keys().collect();
                if head_model != played_model(&base.hrtf.model, &reading.sofas) {
                    changes.push(HEAD_MODEL.to_owned());
                }
                changes
            })
            .unwrap_or_default();
        let mut parameters = profile.params.clone();
        parameters.insert(DEPTH.to_string(), depth(&parameters));
        let (names, presets) = profile_names(profiles);
        let mut state = State {
            enabled: files.enabled,
            failed_modules: faults::modules(&reading.faults),
            faults: reading.faults.clone(),
            configuration_loaded: reading.runtime.is_some(),
            scripts_outdated: reading
                .runtime
                .as_ref()
                .is_some_and(crate::metadata::scripts_outdated),
            device_fault: listening
                .as_ref()
                .and_then(|listening| listening.fault.clone()),
            microphones: reading
                .runtime
                .as_ref()
                .map(Capturing::told)
                .unwrap_or_default(),
            chains: reading.chains.clone().unwrap_or_default(),
            chains_error: reading.chains.clone().err(),
            shared: reading.shared.clone().ok().flatten(),
            shared_error: reading.shared.clone().err(),
            levels: reading.levels.clone().unwrap_or_default(),
            levels_error: reading.levels.clone().err(),
            canceler: reading
                .runtime
                .as_ref()
                .and_then(|runtime| Hosted::told(runtime, CANCELER)),
            voice_filter: reading
                .runtime
                .as_ref()
                .and_then(|runtime| Hosted::told(runtime, CLEANING)),
            profile: profile.name.clone(),
            profile_changes,
            headphone: corrections.headphone,
            hearing: corrections.hearing,
            chosen,
            profiles: names,
            user_profiles: presets,
            parameters,
            standard_curve,
            custom_curve,
            head_model,
            head_models: head_models(&reading.sofas),
            multi_output: files.adjustments.multi_output.clone(),
            ..State::default()
        };
        let caps = match &listening {
            Some(listening) => state.take_device(reading, listening, sink),
            None => Caps::default(),
        };
        (state.limiter, state.ceiling_db) = caps.limiter(&profile.params);
        Ok(state)
    }

    /// Take what `listening` and `sink`, its node, say of the device in
    /// use; the bounds of its graph while processing is on.
    fn take_device(
        &mut self,
        reading: &Reading,
        listening: &Listening,
        sink: Option<Sink<'_>>,
    ) -> Caps {
        let sink = sink.unwrap_or_default();
        let api = sink.api.unwrap_or_default();
        self.device = if sink.name.is_empty() {
            listening
                .key
                .split("::")
                .next()
                .unwrap_or_default()
                .to_string()
        } else {
            sink.name.to_string()
        };
        self.device_description = printable(&listening.description);
        self.device_bluetooth = api == "bluez5";
        self.auto_profile = listening.automatic.clone().unwrap_or_default();
        self.live = self.enabled && listening.graph != ORIGINAL_GRAPH && sink.running;
        listening.key.clone_into(&mut self.device_key);
        self.device_unknown = listening.unknown;
        self.device_multichannel = listening.multichannel;
        self.device_surround = listening.surround;
        let dismissed = reading.files.adjustments.output(&listening.key).dismissed;
        self.asks_kind = listening.unknown && !dismissed && !self.chosen;
        match &reading.runtime {
            Some(runtime) if self.enabled => Caps::told(runtime, api),
            _ => Caps::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{BTreeMap, HEAD_MODEL, HeadModel, Reading, State, worn_on_head};
    use crate::adjustments::{Adjustment, Adjustments};
    use crate::heads::Sofa;
    use crate::microphone_chains::{ChainView, EqPoint, Owner};
    use crate::state_files::Files;

    const KEY: &str = "alsa_output.pci::analog-output-speaker";

    /// Automatic plays Laptop Speaker on [`KEY`], which no file remembers.
    fn reading() -> Reading {
        let listening =
            serde_json::json!({ "key": KEY, "automatic": "Laptop Speaker", "graph": "chain" });
        let runtime = [(
            crate::metadata::LISTENING.to_string(),
            listening.to_string(),
        )]
        .into();
        let empty = (true, Adjustments::default());
        Reading {
            files: Files::changed_to(empty.clone(), empty),
            profiles: crate::profiles::bundled_profiles(),
            runtime: Some(runtime),
            faults: Vec::new(),
            sofas: Vec::new(),
            played_model: None,
            chains: Ok(BTreeMap::new()),
            shared: Ok(None),
            levels: Ok(BTreeMap::new()),
        }
    }

    /// Guards: regression: a SOFA file loaded again under another name is
    /// still the one a device or its profile chose; one that is away plays as
    /// the first model and is no change of the profile's.
    #[test]
    fn own_model_found_by_contents() {
        let own = |name: &str| Sofa {
            name: name.into(),
            sha256: "ab".repeat(32),
        };
        let chosen = HeadModel::Own {
            sofa: own("a.sofa"),
        };
        let shown = |on_profile: bool, sofas: &[Sofa]| {
            let mut reading = reading();
            reading.sofas = sofas.to_vec();
            if on_profile {
                let profile = reading.profiles.get_mut("Laptop Speaker").unwrap();
                profile.hrtf.model = chosen.clone();
            } else {
                reading.files.adjustments.remember(Adjustment {
                    device: KEY.into(),
                    profile: "Laptop Speaker".into(),
                    head_model: Some(chosen.clone()),
                    ..Default::default()
                });
            }
            let state = State::new(&reading, None).unwrap();
            let changed = state.profile_changes.contains(&HEAD_MODEL.to_owned());
            (state.head_model, changed)
        };
        let renamed = [own("b.sofa")];
        assert_eq!(shown(false, &renamed), (chosen.id(), true));
        assert_eq!(shown(true, &renamed), (chosen.id(), false));
        assert_eq!(shown(false, &[]), (HeadModel::default().id(), false));
        assert_eq!(shown(true, &[]), (HeadModel::default().id(), false));
    }

    /// A slider of every microphone's chain writes the entry of each
    /// microphone whose learned curve plays over it, and no chain of its own.
    #[test]
    fn learned_microphones_follow_every_chain() {
        let view = |own, learned: &[EqPoint]| ChainView {
            own,
            mic_eq_learned: learned.to_vec(),
            ..ChainView::default()
        };
        let curve = [EqPoint {
            freq: 100.0,
            q: 1.0,
            gain: 2.0,
        }];
        let mut reading = reading();
        reading.chains = Ok([
            ("learned".to_owned(), view(false, &curve)),
            ("own".to_owned(), view(true, &curve)),
            ("plain".to_owned(), view(false, &[])),
        ]
        .into());
        assert_eq!(
            reading.learned_over_every(),
            [Owner::Microphone("learned".into())]
        );
    }

    /// Guards: regression: the files' entry of a device they do not remember
    /// is none, as the mirror holds none for it, so putting the files back
    /// after a refused change adds nothing; a device they remember has its
    /// own.
    #[test]
    fn held_entry_only_for_remembered_devices() {
        let mut reading = reading();
        let (key, entry) = reading.held_entry().unwrap();
        assert_eq!(key, crate::metadata::entry_key(KEY));
        assert!(entry.is_none());
        let Reading {
            files,
            profiles,
            runtime,
            ..
        } = &mut reading;
        crate::change::set_controls(files, profiles, runtime.as_ref(), &[("bigbass:mix", 0.2)])
            .unwrap();
        assert!(reading.held_entry().unwrap().1.is_some());
    }

    /// Guards: regression: putting the files' entry back while the output
    /// plays something else, for its channels or for another pick of
    /// Automatic's, writes the entry the mirror held, the person's changes in
    /// it.
    #[test]
    fn held_entry_is_the_mirrors() {
        for (chosen, automatic, multichannel) in [
            (Some(true), "original", true),
            (Some(false), "original", true),
            (Some(false), "Headphones", false),
        ] {
            let mut reading = reading();
            reading.files.adjustments.remember(Adjustment {
                device: KEY.into(),
                profile: "Laptop Speaker".into(),
                changes: [("bigbass:mix".to_string(), 0.2)].into(),
                chosen,
                ..Default::default()
            });
            let listening = serde_json::json!({ "key": KEY, "automatic": automatic,
                "multichannel": multichannel, "graph": "original" });
            reading.runtime.as_mut().unwrap().insert(
                crate::metadata::LISTENING.to_string(),
                listening.to_string(),
            );
            let mirror = crate::metadata::mirror_writes(
                &BTreeMap::new(),
                Vec::new(),
                &reading.files,
                &reading.profiles,
                Clone::clone,
            );
            let (key, held) = reading.held_entry().unwrap();
            assert!(held.is_some());
            assert!(mirror.contains(&(key, held)), "{chosen:?} {automatic}");
        }
    }

    /// The `device.form-factor` values of PipeWire's ALSA and libspa-bluez5
    /// devices: only those worn on the head ask no headphone question.
    #[test]
    fn form_factors_worn_on_head() {
        for (form, worn) in [
            ("headphone", true),
            ("headset", true),
            ("hands-free", true),
            ("handsfree", true),
            ("speaker", false),
            ("internal", false),
            ("handset", false),
            ("microphone", false),
            ("webcam", false),
            ("tv", false),
            ("car", false),
            ("hifi", false),
            ("portable", false),
            ("", false),
        ] {
            assert_eq!(worn_on_head(form), worn, "{form}");
        }
    }
}
