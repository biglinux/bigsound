//! `bigsound voice`: Voice by the command itself, through `bigsound_core`'s
//! `voice`. A program remembered or forgotten goes into the files and the
//! mirror under their lock, and WirePlumber loads or unloads the filter as
//! it reads the mirror; the filter's settings go through the microphone
//! app's command line. Choices per playing stream are the window's.

use crate::{VoiceCmd, connect};
use anyhow::Result;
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
        VoiceCmd::Set { name, value } => voice::set_setting(&name, &value)?,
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
/// is remembered, once, for a program such as the Plasma applet.
fn voice_json(sound: &Sound, files: &Files) -> serde_json::Value {
    let graph = sound.graph();
    let devices = graph.metadata(DEVICES);
    let streams: Vec<_> = graph
        .nodes()
        // BigSound's own meters and test tone are not somebody's program.
        .filter(|node| !node.is_ours(&crate::CLI))
        .filter_map(|node| {
            Some(Stream {
                program: voice::program(node)?.to_owned(),
                name: node.program_name(),
                cleaned: voice::cleaned(node, sound.runtime_entries(), devices),
                window_choice: node.serial.is_some_and(|serial| {
                    sound
                        .runtime_entries()
                        .is_some_and(|entries| entries.contains_key(&voice::stream_key(serial)))
                }),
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
    serde_json::json!({ "filter": filter, "programs": programs(&streams, &files.voice_programs) })
}

/// A stream a program plays.
struct Stream {
    program: String,
    name: String,
    cleaned: bool,
    /// The window chose or refused this stream, over its program's choice.
    window_choice: bool,
}

/// One entry per program that plays or is remembered, by name.
fn programs(streams: &[Stream], remembered: &BTreeSet<String>) -> Vec<serde_json::Value> {
    // program -> (name, playing, cleaned, window_choice)
    let mut found: BTreeMap<&str, (&str, bool, bool, bool)> = remembered
        .iter()
        .map(|program| (program.as_str(), (program.as_str(), false, false, false)))
        .collect();
    for stream in streams {
        let entry = found
            .entry(&stream.program)
            .or_insert((&stream.name, false, false, false));
        *entry = (
            &stream.name,
            true,
            entry.2 || stream.cleaned,
            entry.3 || stream.window_choice,
        );
    }
    let mut found: Vec<_> = found.into_iter().collect();
    found.sort_by_key(|(program, (name, _, _, _))| (name.to_lowercase(), *program));
    found
        .into_iter()
        .map(|(program, (name, playing, cleaned, window_choice))| {
            serde_json::json!({
                "program": program,
                "name": name,
                "playing": playing,
                "cleaned": cleaned,
                "remembered": remembered.contains(program),
                "window_choice": window_choice,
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

    /// Two tabs of a browser are one program; a remembered one that plays
    /// nothing is listed too.
    #[test]
    fn programs_are_listed_once_by_name() {
        let stream = |program: &str, name: &str, cleaned, window_choice| Stream {
            program: program.to_owned(),
            name: name.to_owned(),
            cleaned,
            window_choice,
        };
        let streams = [
            stream("zoom", "Zoom", false, false),
            stream("firefox", "Firefox", false, false),
            stream("firefox", "Firefox", true, true),
        ];
        let remembered = BTreeSet::from(["vlc".to_owned(), "zoom".to_owned()]);
        assert_eq!(
            serde_json::Value::from(programs(&streams, &remembered)),
            serde_json::json!([
                {"program": "firefox", "name": "Firefox", "playing": true, "cleaned": true, "remembered": false, "window_choice": true},
                {"program": "vlc", "name": "vlc", "playing": false, "cleaned": false, "remembered": true, "window_choice": false},
                {"program": "zoom", "name": "Zoom", "playing": true, "cleaned": false, "remembered": true, "window_choice": false},
            ])
        );
    }
}
