//! `bigsound voice`: Voice by the command itself, through `bigsound_core`'s
//! `voice`. A program remembered or forgotten goes into the files and the
//! mirror under their lock, and WirePlumber loads or unloads the filter as
//! it reads the mirror; the filter's settings go through the microphone
//! app's command line. A choice for one playing stream goes into the runtime
//! metadata, apart from the window's, and lasts until the stream ends.

use crate::{VoiceCmd, connect};
use anyhow::{Result, ensure};
use bigsound_core::change;
use bigsound_core::faults::describe_mark;
use bigsound_core::metadata::{DEVICES, VoiceFilter};
use bigsound_core::sound::Sound;
use bigsound_core::state::printable;
use bigsound_core::state_files::Files;
use bigsound_core::voice::{self, Readiness};
use std::collections::{BTreeMap, BTreeSet};

pub fn run(cmd: VoiceCmd) -> Result<()> {
    match cmd {
        VoiceCmd::Status { json } => {
            let (sound, files) = (connect()?, Files::read()?);
            if json {
                println!("{}", voice_json(&sound, &files));
            } else {
                print_voice(&sound, &files);
            }
        }
        VoiceCmd::Remember { program } => connect()?
            .change(|files, _, _| change::remember_voice_program(files, &program, true))?,
        VoiceCmd::Forget {
            program,
            keep_playing,
        } => {
            let mut sound = connect()?;
            let before = if keep_playing {
                keep_cleaned(&mut sound, &program)?
            } else {
                Vec::new()
            };
            if let Err(error) =
                sound.change(|files, _, _| change::remember_voice_program(files, &program, false))
            {
                // The program stays remembered: leave the sounds as they were.
                let back: Vec<_> = before
                    .into_iter()
                    .filter(|(serial, _, _)| plays(&sound, *serial))
                    .map(|(_, key, value)| (key, value))
                    .collect();
                if !back.is_empty() {
                    let _ = sound.set_runtime(&back);
                }
                return Err(error.into());
            }
        }
        VoiceCmd::Stream { serial, state } => choose(&mut connect()?, serial, state == "on")?,
        VoiceCmd::Set { name, value } => voice::set_setting(&name, &value)?,
    }
    Ok(())
}

/// Whether a program plays the stream `serial` now.
fn plays(sound: &Sound, serial: u64) -> bool {
    sound.graph().nodes().any(|node| {
        node.serial == Some(serial) && !node.is_ours(&crate::CLI) && voice::program(node).is_some()
    })
}

/// Choose or refuse each of `serials` until it ends, over any choice of the
/// window's. A stream that ended meanwhile keeps no entry: the hook that
/// drops them ran before this wrote it.
fn keep(sound: &mut Sound, serials: &[u64], chosen: bool) -> Result<()> {
    if serials.is_empty() {
        return Ok(());
    }
    ensure!(
        voice::keeps_choices(sound.runtime_entries()),
        "the scripts WirePlumber runs do not read this choice yet: restart WirePlumber (log out and in)"
    );
    let value = if chosen {
        voice::CHOSEN
    } else {
        voice::REFUSED
    };
    let writes: Vec<_> = serials
        .iter()
        .flat_map(|&serial| {
            [
                (voice::kept_key(serial), Some(value.to_owned())),
                (voice::stream_key(serial), None),
            ]
        })
        .collect();
    sound.set_runtime(&writes)?;
    let gone: Vec<_> = serials
        .iter()
        .filter(|&&serial| !plays(sound, serial))
        .map(|&serial| (voice::kept_key(serial), None))
        .collect();
    if !gone.is_empty() {
        sound.set_runtime(&gone)?;
    }
    Ok(())
}

/// Choose or refuse the playing stream `serial`, over its program's choice.
fn choose(sound: &mut Sound, serial: u64, chosen: bool) -> Result<()> {
    let gone = "no program plays that stream: `bigsound voice status` lists them";
    ensure!(plays(sound, serial), gone);
    keep(sound, &[serial], chosen)?;
    ensure!(plays(sound, serial), gone);
    Ok(())
}

/// Give every stream of `program` cleaned now that choice until it ends, so
/// forgetting the program leaves it as it sounds; a stream refused is left
/// as it is. The entries replaced, by stream, to put back.
fn keep_cleaned(sound: &mut Sound, program: &str) -> Result<Vec<(u64, String, Option<String>)>> {
    let graph = sound.graph();
    let runtime = sound.runtime_entries();
    let devices = graph.metadata(DEVICES);
    let serials: Vec<u64> = graph
        .nodes()
        .filter(|node| !node.is_ours(&crate::CLI) && voice::program(node) == Some(program))
        .filter(|node| voice::cleaned(node, runtime, devices))
        .filter_map(|node| node.serial)
        .collect();
    let before = serials
        .iter()
        .flat_map(|&serial| {
            [voice::kept_key(serial), voice::stream_key(serial)].map(|key| {
                let held = runtime.and_then(|entries| entries.get(&key)).cloned();
                (serial, key, held)
            })
        })
        .collect();
    keep(sound, &serials, true)?;
    Ok(before)
}

fn print_voice(sound: &Sound, files: &Files) {
    let graph = sound.graph();
    let devices = graph.metadata(DEVICES);
    let mut streams: Vec<_> = graph
        .nodes()
        .filter_map(|node| Some((node.serial?, voice::program(node)?, node)))
        .collect();
    streams.sort_by_key(|(serial, _, _)| *serial);
    let cleaned = |node| voice::cleaned(node, sound.runtime_entries(), devices);
    let chosen =
        !files.voice_programs.is_empty() || streams.iter().any(|(_, _, node)| cleaned(node));
    let shown = shown(&voice::readiness(graph, chosen));
    println!("filter: {shown}");
    if let Some(settings) = devices.and_then(VoiceFilter::told) {
        println!(
            "settings: model {}, intensity {}, {}",
            printable(&settings.model),
            settings.intensity,
            printable(&settings.channels)
        );
    }
    for (serial, program, node) in streams {
        println!(
            "stream {serial}: {} {} \"{}\" (program \"{}\")",
            if cleaned(node) { "cleaned" } else { "plain  " },
            printable(node.app_name.as_deref().unwrap_or(program)),
            printable(node.media_name.as_deref().unwrap_or_default()),
            printable(program)
        );
    }
    for program in &files.voice_programs {
        println!("remembered: {}", printable(program));
    }
}

/// `voice status --json`: what Voice can do, and each program that plays or
/// is remembered, once, with the streams it plays, for a program such as the
/// Plasma applet.
fn voice_json(sound: &Sound, files: &Files) -> serde_json::Value {
    let graph = sound.graph();
    let devices = graph.metadata(DEVICES);
    let streams: Vec<_> = graph
        .nodes()
        // BigSound's own meters and test tone are not somebody's program.
        .filter(|node| !node.is_ours(&crate::CLI))
        .filter_map(|node| {
            let name = node.program_name();
            let media = node
                .media_name
                .as_deref()
                .map(str::trim)
                .unwrap_or_default();
            // Chromium calls every tab's stream "Playback", which says nothing.
            let media = if media == "Playback" || media == name {
                ""
            } else {
                media
            };
            Some(Stream {
                serial: node.serial?,
                program: voice::program(node)?.to_owned(),
                media: media.to_owned(),
                cleaned: voice::cleaned(node, sound.runtime_entries(), devices),
                name,
            })
        })
        .collect();
    let chosen = !files.voice_programs.is_empty() || streams.iter().any(|stream| stream.cleaned);
    let filter = match voice::readiness(graph, chosen) {
        Readiness::NotLoaded => "not-loaded",
        Readiness::Running => "running",
        Readiness::Starting => "starting",
        Readiness::Idle => "idle",
        Readiness::Fault(_) => "fault",
        Readiness::Failed => "failed",
    };
    serde_json::json!({ "filter": filter, "programs": programs(streams, &files.voice_programs) })
}

/// A stream a program plays.
struct Stream {
    serial: u64,
    program: String,
    name: String,
    /// What the stream says it plays; empty when it says nothing.
    media: String,
    cleaned: bool,
}

/// One entry per program that plays or is remembered, by name, each with its
/// streams from the oldest.
fn programs(mut streams: Vec<Stream>, remembered: &BTreeSet<String>) -> Vec<serde_json::Value> {
    streams.sort_by_key(|stream| stream.serial);
    // program -> (name, streams)
    let mut found: BTreeMap<&str, (&str, Vec<serde_json::Value>)> = remembered
        .iter()
        .map(|program| (program.as_str(), (program.as_str(), Vec::new())))
        .collect();
    for stream in &streams {
        let (name, playing) = found
            .entry(&stream.program)
            .or_insert((&stream.name, Vec::new()));
        *name = &stream.name;
        playing.push(serde_json::json!({
            "serial": stream.serial,
            "media": stream.media,
            "cleaned": stream.cleaned,
        }));
    }
    let mut found: Vec<_> = found.into_iter().collect();
    found.sort_by_key(|(program, (name, _))| (name.to_lowercase(), *program));
    found
        .into_iter()
        .map(|(program, (name, streams))| {
            serde_json::json!({
                "program": program,
                "name": name,
                "remembered": remembered.contains(program),
                "streams": streams,
            })
        })
        .collect()
}

/// What Voice can do, as the command says it.
pub fn shown(readiness: &Readiness) -> String {
    match readiness {
        Readiness::NotLoaded => "BigSound's WirePlumber configuration is not loaded: restart \
                                 WirePlumber (systemctl --user restart wireplumber.service)"
            .to_string(),
        Readiness::Running => "running".to_string(),
        Readiness::Starting => "starting".to_string(),
        Readiness::Idle => "off, nothing chosen".to_string(),
        Readiness::Fault(label) => format!("refused: {}", describe_mark(label)),
        Readiness::Failed => "failed to load: restart WirePlumber \
                              (systemctl --user restart wireplumber.service)"
            .to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two tabs of a browser are one program with two streams; a remembered
    /// one that plays nothing is listed too.
    #[test]
    fn programs_are_listed_once_with_their_streams() {
        let stream = |serial, program: &str, name: &str, media: &str, cleaned| Stream {
            serial,
            program: program.to_owned(),
            name: name.to_owned(),
            media: media.to_owned(),
            cleaned,
        };
        let streams = vec![
            stream(30, "zoom", "Zoom", "", false),
            stream(20, "firefox", "Firefox", "Lecture", true),
            stream(10, "firefox", "Firefox", "", false),
        ];
        let remembered = BTreeSet::from(["vlc".to_owned(), "zoom".to_owned()]);
        assert_eq!(
            serde_json::Value::from(programs(streams, &remembered)),
            serde_json::json!([
                {"program": "firefox", "name": "Firefox", "remembered": false, "streams": [
                    {"serial": 10, "media": "", "cleaned": false},
                    {"serial": 20, "media": "Lecture", "cleaned": true},
                ]},
                {"program": "vlc", "name": "vlc", "remembered": true, "streams": []},
                {"program": "zoom", "name": "Zoom", "remembered": true, "streams": [
                    {"serial": 30, "media": "", "cleaned": false},
                ]},
            ])
        );
    }
}
