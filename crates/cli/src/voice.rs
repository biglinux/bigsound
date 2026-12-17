//! `bigsound voice`: Voice by the command itself, through `bigsound_core`'s
//! `voice`. A program remembered or forgotten goes into the files and the
//! mirror under their lock, and WirePlumber loads or unloads the filter as
//! it reads the mirror; the filter's settings go through the microphone
//! app's command line. A choice for one playing stream goes into the runtime
//! metadata, as the window's does, and lasts until the stream ends.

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
        VoiceCmd::Forget { program } => connect()?
            .change(|files, _, _| change::remember_voice_program(files, &program, false))?,
        VoiceCmd::Stream { serial, state } => choose(&mut connect()?, serial, state == "on")?,
        VoiceCmd::Set { name, value } => voice::set_setting(&name, &value)?,
    }
    Ok(())
}

/// Choose or refuse the playing stream `serial`, over its program's choice,
/// as the window's Voice button does.
fn choose(sound: &mut Sound, serial: u64, chosen: bool) -> Result<()> {
    let plays = |sound: &Sound| {
        sound.graph().nodes().any(|node| {
            node.serial == Some(serial)
                && !node.is_ours(&crate::CLI)
                && voice::program(node).is_some()
        })
    };
    let gone = "no program plays that stream: `bigsound voice status` lists them";
    ensure!(plays(sound), gone);
    let value = if chosen {
        voice::CHOSEN
    } else {
        voice::REFUSED
    };
    let key = voice::stream_key(serial);
    sound.set_runtime(&[(key.clone(), Some(value.to_owned()))])?;
    // A stream that ended meanwhile drops no entry written after it did.
    if !plays(sound) {
        sound.set_runtime(&[(key, None)])?;
        anyhow::bail!(gone);
    }
    Ok(())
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
