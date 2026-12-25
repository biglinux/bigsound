#![expect(
    clippy::disallowed_methods,
    reason = "tests read only files they made, the repository holds or /proc shows"
)]

use super::*;
use crate::config::{AppSettings, MicrophoneChain};
use std::io::ErrorKind;
use std::path::Path;

/// The settings `bytes` hold, through the loader every writer uses; `None`
/// writes no file.
fn load(bytes: Option<&[u8]>) -> std::io::Result<AppSettings> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    if let Some(bytes) = bytes {
        std::fs::write(&path, bytes).unwrap();
    }
    AppSettings::load_from_strict(&path)
}

fn param(entry: &Value, key: &str) -> f64 {
    entry["params"][key]
        .as_f64()
        .unwrap_or_else(|| panic!("{key} in {entry}"))
}

/// A case, the settings file (none for no file), controls the entry holds,
/// and its model (none for no graph).
type Row = (
    &'static str,
    Option<&'static [u8]>,
    &'static [(&'static str, f64)],
    Option<&'static str>,
);

/// Each row's controls, through the loader (values: see `rows`).
#[test]
fn renderer_maps_settings_through_loader() {
    for (case, bytes, wanted, model) in rows() {
        let entry = every_microphone(&load(bytes).unwrap(), None);
        match model {
            Some(model) => {
                assert_eq!(entry["graph"], VOICE_GRAPH, "{case}");
                assert_eq!(entry["model"], model, "{case}");
                for (key, value) in wanted {
                    let got = param(&entry, key);
                    // f32 settings widen to f64 past the rows' digits.
                    assert!(
                        (got - value).abs() < 1e-6,
                        "{case}: {key} = {got}, not {value}"
                    );
                }
            }
            None => assert_eq!(entry, json!({ "graph": ORIGINAL_GRAPH }), "{case}"),
        }
    }
}

/// DFN3 caps at 30 dB and DPDFNet at 48 dB at full strength, the default;
/// 90 % of DPDFNet keeps 1 - 0.9 (1 - 2^-4.8) of the noise's loudness (29.2 dB)
/// and half of DFN3 0.5625 (8.3 dB); BigLoud's Even out is
/// 0.9 × √intensity, 0.636 at the default 50 %.
fn rows() -> [Row; 10] {
    [
        (
            "no file: the defaults",
            None,
            &[
                ("voice:Attenuation Limit (dB)", 30.0),
                ("voice:Voice gate depth (dB)", 40.0),
                ("gate:Open Threshold", 0.0),
                ("hpf:Freq", 5.0),
                ("voiceeq:6 gain", 0.0),
                ("voiceeq:preamp", 0.0),
                ("bigloud:even", 0.636_396_1),
                ("bigloud:limiter", 1.0),
                ("bigloud:ceiling_db", -1.0),
                ("bigloud:release_ms", 100.0),
            ],
            Some("dfn3"),
        ),
        (
            "an empty object: the defaults",
            Some(b"{}"),
            &[("voice:Attenuation Limit (dB)", 30.0)],
            Some("dfn3"),
        ),
        (
            "half strength",
            Some(br#"{"noise_reduction":{"strength":0.5}}"#),
            &[("voice:Attenuation Limit (dB)", 8.3)],
            Some("dfn3"),
        ),
        (
            "DPDFNet at 90 %",
            Some(br#"{"noise_reduction":{"model":13,"strength":0.9}}"#),
            &[
                ("voice:Attenuation Limit (dB)", 29.2),
                ("voice:Voice gate depth (dB)", 40.0),
            ],
            Some("dpdfnet"),
        ),
        (
            "a gate and high-pass saved before they left: open",
            Some(
                br#"{"gate":{"enabled":true,"intensity":50},
                    "hpf":{"enabled":true,"frequency":120}}"#,
            ),
            &[
                ("gate:Open Threshold", 0.0),
                ("gate:Close Threshold", 0.0),
                ("hpf_pre:Freq", 5.0),
                ("hpf:Freq", 5.0),
            ],
            Some("dfn3"),
        ),
        (
            "compressor, equalizer and no gain safety",
            Some(
                br#"{"compressor":{"enabled":true,"intensity":0.5},
                    "equalizer":{"enabled":true,"bands":[0,0,0,0,0,3,0,0,0,-2]},
                    "gain_safety":"unrestricted"}"#,
            ),
            &[
                ("bigloud:even", 0.636_396_1),
                ("bigloud:limiter", 0.0),
                ("voiceeq:6 gain", 3.0),
                ("voiceeq:12 gain", -2.0),
                ("voiceeq:12 freq", 16000.0),
                ("voiceeq:12 q", 0.707),
                ("voiceeq:12 kind", 3.0),
            ],
            Some("dfn3"),
        ),
        (
            "nothing on but a de-esser saved before it was retired",
            Some(
                br#"{"noise_reduction":{"enabled":false},
                     "compressor":{"enabled":false},"deesser":{"enabled":true}}"#,
            ),
            &[("voice:Attenuation Limit (dB)", 0.0), ("bigloud:even", 0.0)],
            Some("dfn3"),
        ),
        (
            "values past their ranges are held in them",
            Some(
                br#"{"noise_reduction":{"strength":7.0},
                     "compressor":{"enabled":true,"intensity":3.0}}"#,
            ),
            &[
                ("voice:Attenuation Limit (dB)", 30.0),
                ("bigloud:even", 0.9),
            ],
            Some("dfn3"),
        ),
        (
            "noise reduction off under the compressor: no noise removed, no gate",
            Some(br#"{"noise_reduction":{"enabled":false}}"#),
            &[
                ("voice:Attenuation Limit (dB)", 0.0),
                ("voice:Voice gate depth (dB)", 0.0),
            ],
            Some("dfn3"),
        ),
        (
            "the microphone switched off",
            Some(br#"{"mic_bypass":true,"compressor":{"enabled":true}}"#),
            &[],
            None,
        ),
    ]
}

/// The graph's gate and high-pass, which the Voice filter sets: the gate at
/// 50 of 50, or past it, opens at -30 dBFS, holds 100 ms and releases over
/// 150 ms; both high-passes take the cutoff.
#[test]
fn graph_gate_high_pass_controls() {
    for intensity in [50, 255] {
        let settings = AppSettings {
            gate: crate::config::GateConfig {
                enabled: true,
                intensity,
            },
            hpf: crate::config::HpfConfig {
                enabled: true,
                frequency: 120.0,
            },
            ..AppSettings::default()
        };
        let params = params(&settings, false);
        let wanted = [
            ("gate:Open Threshold", 0.031_622_776_601_683_79),
            ("gate:Close Threshold", 0.031_622_776_601_683_79),
            ("gate:Attack (s)", 0.002),
            ("gate:Hold (s)", 0.1),
            ("gate:Release (s)", 0.15),
            ("hpf_pre:Freq", 120.0),
            ("hpf:Freq", 120.0),
        ];
        for (key, value) in wanted {
            let got = params[key];
            assert!(
                (got - value).abs() < 1e-9,
                "{intensity}: {key} = {got}, not {value}"
            );
        }
    }
}

/// The loader refuses what it cannot read, so nothing is rendered from a
/// default standing in for the person's file.
#[test]
fn renderer_refuses_unreadable_settings() {
    let nested = format!("{}{}", "[".repeat(200), "]".repeat(200));
    let rows: [(&str, &[u8]); 5] = [
        ("not JSON", b"{broken"),
        ("not an object", b"[1, 2]"),
        ("not UTF-8", b"{\"ui\": \"\xff\xfe\"}"),
        ("nesting past the parser's limit", nested.as_bytes()),
        (
            "a value of the wrong type",
            br#"{"noise_reduction":{"strength":"loud"}}"#,
        ),
    ];
    for (case, bytes) in rows {
        let error = load(Some(bytes)).expect_err(case);
        assert_eq!(error.kind(), ErrorKind::InvalidData, "{case}");
    }
}

/// A chain kept as `json` reads.
fn kept(json: Value) -> MicrophoneChain {
    MicrophoneChain::parse(json.as_object().unwrap()).unwrap()
}

/// The entries of `written` once `writes` are made.
fn applied(
    mut written: BTreeMap<String, String>,
    writes: Vec<(String, Option<String>)>,
) -> BTreeMap<String, String> {
    for (key, value) in writes {
        match value {
            Some(value) => written.insert(key, value),
            None => written.remove(&key),
        };
    }
    written
}

/// The microphones' own entries are those of the chains kept, no more:
/// one written for a microphone without a chain goes, one with a chain is
/// rendered whether or not its microphone is plugged in.
#[test]
fn writes_bring_mirror_in_line() {
    let settings = AppSettings::default();
    let written = BTreeMap::from([
        (
            "capture.alsa_input.usb::analog-input-mic".to_owned(),
            "{}".to_owned(),
        ),
        ("device.alsa_output.x".to_owned(), "{}".to_owned()),
    ]);
    let chains = BTreeMap::from([
        (
            "alsa_input.pci::analog-input-internal-mic".to_owned(),
            kept(json!({ "compressor": { "enabled": true } })).over(&settings),
        ),
        (
            "alsa_input.absent".to_owned(),
            kept(json!({})).over(&settings),
        ),
    ]);
    let writes = capture_writes(&written, &settings, &chains, None, None);
    let keys: Vec<(&str, bool)> = writes
        .iter()
        .map(|(key, value)| (key.as_str(), value.is_some()))
        .collect();
    assert_eq!(
        keys,
        [
            (MICROPHONE_SWITCH, true),
            (EVERY_MICROPHONE, true),
            (ECHO_CANCEL, true),
            (LEVELING, true),
            (VOICE_FILTER, true),
            ("capture.alsa_input.absent", true),
            ("capture.alsa_input.pci::analog-input-internal-mic", true),
            ("capture.alsa_input.usb::analog-input-mic", false),
        ]
    );
    let written = applied(written, writes);
    assert_eq!(written[MICROPHONE_SWITCH], "1");
    let own: Vec<&String> = written
        .keys()
        .filter(|key| key.starts_with(MICROPHONE_PREFIX))
        .collect();
    let wanted: Vec<String> = chains.keys().map(|key| microphone_key(key)).collect();
    assert_eq!(own, wanted.iter().collect::<Vec<_>>());
    assert_eq!(capture_writes(&written, &settings, &chains, None, None), []);
    let none = capture_writes(&written, &settings, &BTreeMap::new(), None, None);
    assert_eq!(
        applied(written, none)
            .keys()
            .filter(|key| key.starts_with(MICROPHONE_PREFIX))
            .count(),
        0
    );
}

/// The script loads the graph of an entry no filter asks for only where the
/// automatic volume is on, and is told each microphone where that is not as
/// its name has it.
#[test]
fn leveling_alone_asks_for_the_graph() {
    let mut settings = AppSettings::default();
    assert_eq!(every_microphone(&settings, None).get(FOR_LEVELING), None);
    cascade_mic_off(&mut settings);
    let alone = every_microphone(&settings, None);
    assert_eq!(alone[FOR_LEVELING], true);
    assert_eq!(alone["graph"], VOICE_GRAPH);
    settings.mic_bypass = true;
    let bypassed = every_microphone(&settings, None);
    assert_eq!(bypassed, json!({ "graph": ORIGINAL_GRAPH }));

    let devices = &mut settings.mic_calibration.devices;
    for (name, automatic) in [
        ("alsa_input.off", Some(false)),
        ("alsa_input.on", Some(true)),
        ("alsa_input.x.pro-input-0", Some(true)),
        ("alsa_input.y.pro-input-0", None),
    ] {
        devices.entry(name.to_owned()).or_default().automatic = automatic;
    }
    assert_eq!(
        leveling(&settings),
        json!({ "alsa_input.off": false, "alsa_input.x.pro-input-0": true })
    );
}

/// Only the calibrated microphone's entry carries the marker the script
/// echoes, and the publish after the pass rewrites that entry without it.
#[test]
fn calibrated_entry_marked() {
    let settings = AppSettings::default();
    let own = BTreeMap::from([
        ("alsa_input.a".to_owned(), settings.clone()),
        ("alsa_input.b".to_owned(), settings.clone()),
    ]);
    let marked = |writes: &[(String, Option<String>)]| -> Vec<String> {
        writes
            .iter()
            .filter(|(_, value)| {
                let entry: Value = serde_json::from_str(value.as_deref().unwrap()).unwrap();
                entry.get(CALIBRATING) == Some(&json!(true))
            })
            .map(|(key, _)| key.clone())
            .collect()
    };
    let calibrating = capture_writes(
        &BTreeMap::new(),
        &settings,
        &own,
        None,
        Some("alsa_input.a"),
    );
    assert_eq!(marked(&calibrating), ["capture.alsa_input.a"]);
    let after = capture_writes(
        &applied(BTreeMap::new(), calibrating),
        &settings,
        &own,
        None,
        None,
    );
    let keys: Vec<&str> = after.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(keys, ["capture.alsa_input.a"]);
    assert_eq!(marked(&after), Vec::<String>::new());
}

/// Oracle: a chain kept for one microphone renders the entry the same
/// settings render through the app's settings file, for every microphone,
/// the app's other settings (the master switch, gain safety) around it.
#[test]
fn own_chain_renders_as_global() {
    let rows: [(&str, Value, &[u8]); 4] = [
        ("defaults", json!({}), b"{}"),
        (
            "DPDFNet at 40 %",
            json!({ "noise_reduction": { "model": 13, "strength": 0.4 } }),
            br#"{"noise_reduction":{"model":13,"strength":0.4}}"#,
        ),
        (
            "compressor and equalizer, without gain safety",
            json!({ "compressor": { "enabled": true, "intensity": 0.5 },
                    "equalizer": { "enabled": true, "bands": [0, 0, 3, 0, 0, 0, 0, 0, 0, -2] } }),
            br#"{"compressor":{"enabled":true,"intensity":0.5},"gain_safety":"unrestricted",
                 "equalizer":{"enabled":true,"bands":[0,0,3,0,0,0,0,0,0,-2]}}"#,
        ),
        (
            "nothing on: no graph",
            json!({ "noise_reduction": { "enabled": false } }),
            br#"{"noise_reduction":{"enabled":false}}"#,
        ),
    ];
    for (case, chain, global) in rows {
        let through_global = load(Some(global)).unwrap();
        let app = AppSettings {
            gain_safety: through_global.gain_safety,
            ..AppSettings::default()
        };
        let own = every_microphone(&kept(chain).over(&app), None);
        assert_eq!(own, every_microphone(&through_global, None), "{case}");
    }
    let off = AppSettings {
        mic_bypass: true,
        ..AppSettings::default()
    };
    let own = every_microphone(
        &kept(json!({ "compressor": { "enabled": true } })).over(&off),
        None,
    );
    assert_eq!(
        own,
        json!({ "graph": ORIGINAL_GRAPH }),
        "the master switch holds every microphone"
    );
}

/// The controls of each graph's text are what [`entry_of`] renders
/// for the defaults of its model and of Only my voice: a microphone plays
/// the same before the app published anything. The text adds the startup
/// mute and the mixdown, which no setting moves.
#[test]
fn graph_texts_start_at_rendered_defaults() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../configs/wireplumber/80-bigsound.conf.in");
    let conf = std::fs::read_to_string(path).unwrap();
    let section = conf
        .split_once("\nbigsound.capture-graphs = {\n")
        .and_then(|(_, rest)| rest.split_once("\n}\n"))
        .expect("the capture graphs")
        .0;
    for (model, noise) in [
        ("dfn3", json!({ "model": 11 })),
        ("dpdfnet", json!({ "model": 13 })),
        (
            "voxlock",
            json!({ "enabled": false, "only_my_voice": true }),
        ),
        (
            "dfn3-voxlock",
            json!({ "model": 11, "only_my_voice": true }),
        ),
        (
            "dpdfnet-voxlock",
            json!({ "model": 13, "only_my_voice": true }),
        ),
        ("voice-isolator", json!({ "model": 15 })),
        (
            "voice-isolator-voxlock",
            json!({ "model": 15, "only_my_voice": true }),
        ),
        ("voice-isolator-vulkan", json!({ "model": 16 })),
        (
            "voice-isolator-vulkan-voxlock",
            json!({ "model": 16, "only_my_voice": true }),
        ),
    ] {
        let settings: AppSettings =
            serde_json::from_value(json!({ "noise_reduction": noise })).unwrap();
        let rendered = entry_of(&settings, None);
        assert_eq!(rendered["model"], model);
        let nr = &settings.noise_reduction;
        assert_eq!(
            graph_parts(model),
            Some((nr.enabled.then_some(nr.model), nr.only_my_voice))
        );
        // bigsound status and its doctor say the graph's parts as core reads them.
        let described = bigsound_core::metadata::describe_model(model);
        assert_eq!(
            described.contains(nr.model.word()),
            nr.enabled,
            "{described}"
        );
        assert_eq!(
            described.contains("only my voice"),
            nr.only_my_voice,
            "{described}"
        );
        let mut wanted: BTreeMap<String, f64> = rendered["params"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, value)| (key.clone(), value.as_f64().unwrap()))
            .collect();
        if model.starts_with("dfn3") {
            wanted.insert("voice:Startup mute (ms)".into(), 0.0);
            // 18 dB and its inverse: the filter's output is as loud as its input.
            wanted.insert("louder:Mult".into(), 7.943_282);
            wanted.insert("quieter:Mult".into(), 1.0 / 7.943_282);
            if nr.only_my_voice {
                wanted.insert("quieter_raw:Mult".into(), 1.0 / 7.943_282);
            }
        }
        let body = section
            .split_once(&format!("\n        {model} = {{\n"))
            .and_then(|(_, rest)| rest.split_once("\n        }\n"))
            .unwrap_or_else(|| panic!("model {model}"))
            .0;
        let (mono, stereo) = body.split_once("\n            stereo = {\n").unwrap();
        assert_close(&controls(mono), &wanted, model);
        let mut with_mixdown = wanted.clone();
        with_mixdown.insert("mixdown:Gain 1".into(), 0.5);
        with_mixdown.insert("mixdown:Gain 2".into(), 0.5);
        assert_close(&controls(stereo), &with_mixdown, model);
    }
}

fn assert_close(got: &BTreeMap<String, f64>, wanted: &BTreeMap<String, f64>, model: &str) {
    assert_eq!(
        got.keys().collect::<Vec<_>>(),
        wanted.keys().collect::<Vec<_>>(),
        "{model}"
    );
    // The settings hold f32 values, which widen to f64 with digits past the
    // text's (0.3 widens to 0.30000001192092896).
    for (key, value) in wanted {
        assert!(
            (got[key] - value).abs() < 1e-6,
            "{model} {key}: {} in the text, {value} rendered",
            got[key]
        );
    }
}

/// `<node>:<control>` → value of every `"control" = number` in `text`, the
/// node being the last `name = ` before it.
fn controls(text: &str) -> BTreeMap<String, f64> {
    let mut found = BTreeMap::new();
    let mut node = "";
    for line in text.lines() {
        if let Some((_, rest)) = line
            .split_once("name = ")
            .or_else(|| line.split_once("name    = "))
        {
            node = rest.split_whitespace().next().unwrap();
        }
        let parts: Vec<&str> = line.split('"').collect();
        for pair in parts[1..].chunks(2) {
            let [key, after] = pair else { continue };
            let Some(value) = after.trim_start().strip_prefix('=') else {
                continue;
            };
            let Some(number) = value.split_whitespace().next().and_then(|v| v.parse().ok()) else {
                continue;
            };
            found.insert(format!("{node}:{key}"), number);
        }
    }
    found
}

/// After the canceler the denoiser's gate holds at most -20 dB, gentler,
/// so it stops over-suppressing double-talk; alone it holds -10 dB, its
/// lowest, at any quiet-pauses depth, since the voice gate that runs with
/// the noise filter mutes the pauses.
#[test]
fn canceler_softens_snr_gate() {
    for depth in [0, 100] {
        let mut settings = AppSettings::default();
        settings.noise_reduction.silence_depth = depth;
        let entry = every_microphone(&settings, None);
        assert_eq!(param(&entry, MIN_SNR_GATE), -10.0, "{depth}");
        assert_eq!(
            entry["canceller"],
            json!({ MIN_SNR_GATE: -20.0 }),
            "{depth}"
        );
    }
    let mut dpdfnet = AppSettings::default();
    dpdfnet.noise_reduction.model = crate::config::NoiseModel::Dpdfnet;
    assert_eq!(every_microphone(&dpdfnet, None)["canceller"], json!({}));
}

/// The canceler is asked the saved mode, `off` while the master switch is
/// off whatever the mode, and each experimental switch as saved.
#[test]
fn echo_request_follows_mode_and_switch() {
    let rows = [
        (EchoMode::Automatic, false, "auto"),
        (EchoMode::Always, false, "on"),
        (EchoMode::Never, false, "off"),
        (EchoMode::Always, true, "off"),
    ];
    for (mode, bypass, word) in rows {
        let mut settings = AppSettings::default();
        settings.echo_cancel.mode = mode;
        settings.mic_bypass = bypass;
        assert_eq!(echo_request(&settings)["mode"], word, "{mode:?} {bypass}");
    }
    assert_eq!(
        echo_request(&AppSettings::default()),
        json!({ "mode": "auto" })
    );
}

/// The master switch clears every reason for microphone processing, the
/// canceler's mode included; each effect alone asks for the graph again.
#[test]
fn master_switch_and_each_effect() {
    let mut settings = AppSettings::default();
    assert!(mic_chain_wanted(&settings));
    cascade_mic_off(&mut settings);
    assert!(!mic_chain_wanted(&settings) && !filter_wanted(&settings));
    assert_eq!(settings.echo_cancel.mode, EchoMode::Never);
    let setters: [(&str, fn(&mut AppSettings)); 3] = [
        ("noise_reduction", |s| s.noise_reduction.enabled = true),
        ("equalizer", |s| {
            s.equalizer.enabled = true;
            s.equalizer.points[6].gain = 3.0;
        }),
        ("compressor", |s| s.compressor.enabled = true),
    ];
    for (name, enable) in setters {
        let mut s = settings.clone();
        enable(&mut s);
        assert!(filter_wanted(&s), "{name} alone asks for the graph");
    }
    let mut flat = settings.clone();
    flat.equalizer.enabled = true;
    assert!(!filter_wanted(&flat), "a flat equalizer shapes nothing");
}

/// VoxLock's `name: value` controls in `entry`.
fn voxlock_params(entry: &Value) -> Vec<(&str, f64)> {
    entry["params"]
        .as_object()
        .unwrap()
        .iter()
        .filter_map(|(key, value)| Some((key.strip_prefix("voxlock:")?, value.as_f64()?)))
        .collect()
}

/// Oracle: speech-enhancement-native's docs/voxlock.md. After a denoiser,
/// VoxLock runs the voice gate on `Raw` with the denoiser's delay as its
/// lead (DeepFilterNet3 1919 samples, DPDFNet 2880) and the denoiser's own
/// gate off; alone it leads by nothing and takes the gate the person chose.
/// It has no attenuation limit, so the strength reaches the denoiser alone.
#[test]
fn only_my_voice_follows_the_noise_filter() {
    let mut settings = AppSettings::default();
    settings.noise_reduction.only_my_voice = true;
    let entry = every_microphone(&settings, None);
    assert_eq!(entry["model"], "dfn3-voxlock");
    assert_eq!(entry.get(FALLBACK), None);
    assert_eq!(param(&entry, "voice:Voice gate depth (dB)"), 0.0);
    assert_eq!(param(&entry, "voice:Attenuation Limit (dB)"), 30.0);
    assert_eq!(
        voxlock_params(&entry),
        [
            ("Raw lead (samples)", 1919.0),
            ("Voice gate depth (dB)", 40.0),
            ("Voice sensitivity (1 sensitive, 3 normal, 5 strict)", 3.0),
        ]
    );
    settings.noise_reduction.strength = 0.3;
    let weaker = every_microphone(&settings, None);
    assert_eq!(voxlock_params(&weaker), voxlock_params(&entry));
    assert!(param(&weaker, "voice:Attenuation Limit (dB)") < 30.0);

    settings.noise_reduction.model = NoiseModel::Dpdfnet;
    let dpdfnet = every_microphone(&settings, None);
    assert_eq!(dpdfnet["model"], "dpdfnet-voxlock");
    assert_eq!(param(&dpdfnet, "voice:Voice gate depth (dB)"), 0.0);
    assert_eq!(param(&dpdfnet, "voxlock:Raw lead (samples)"), 2880.0);
    assert_eq!(param(&dpdfnet, "voxlock:Voice gate depth (dB)"), 40.0);

    settings.noise_reduction.model = NoiseModel::Dfn3;
    settings.noise_reduction.enabled = false;
    let alone = every_microphone(&settings, None);
    assert_eq!(alone["model"], "voxlock");
    assert_eq!(param(&alone, "voxlock:Raw lead (samples)"), 0.0);
    assert_eq!(param(&alone, "voxlock:Voice gate depth (dB)"), 40.0);
    let denoiser = alone["params"]
        .as_object()
        .unwrap()
        .keys()
        .find(|key| key.starts_with("voice:"));
    assert_eq!(denoiser, None);
    assert_eq!(alone["canceller"], json!({}));
}

/// Only my voice without VoxLock's plugin or a voice plays the noise filter
/// as chosen, passing through while it is off, and says which is missing;
/// nothing else tells one.
#[test]
fn only_my_voice_falls_back_to_the_noise_filter() {
    let mut settings = AppSettings::default();
    settings.noise_reduction.only_my_voice = true;
    for (missing, word) in [
        (Missing::Plugin, "voxlock-plugin-missing"),
        (Missing::Voice, "voxlock-voice-missing"),
    ] {
        let entry = every_microphone(&settings, Some(missing));
        assert_eq!(entry["model"], "dfn3", "{word}");
        assert_eq!(entry[FALLBACK], word);
        assert_eq!(voxlock_params(&entry), []);
        let mut alone = settings.clone();
        alone.noise_reduction.only_my_voice = false;
        assert_eq!(entry["params"], every_microphone(&alone, None)["params"]);
    }
    let mut plain = settings.clone();
    plain.noise_reduction.only_my_voice = false;
    assert_eq!(
        every_microphone(&plain, Some(Missing::Voice)),
        every_microphone(&plain, None)
    );

    settings.noise_reduction.enabled = false;
    let idle = every_microphone(&settings, Some(Missing::Voice));
    assert_eq!(idle["model"], "dfn3");
    assert_eq!(idle[FALLBACK], "voxlock-voice-missing");
    assert_eq!(param(&idle, "voice:Attenuation Limit (dB)"), 0.0);

    settings.noise_reduction.enabled = true;
    let own = BTreeMap::from([("alsa_input.own".to_owned(), settings)]);
    let writes = capture_writes(
        &BTreeMap::new(),
        &AppSettings::default(),
        &own,
        Some(Missing::Voice),
        None,
    );
    let fallbacks: Vec<(&str, Option<String>)> = writes
        .iter()
        .filter(|(key, _)| key.starts_with(EVERY_MICROPHONE))
        .map(|(key, value)| {
            let entry: Value = serde_json::from_str(value.as_deref().unwrap()).unwrap();
            (key.as_str(), entry[FALLBACK].as_str().map(str::to_owned))
        })
        .collect();
    assert_eq!(
        fallbacks,
        [
            ("capture", None),
            (
                "capture.alsa_input.own",
                Some("voxlock-voice-missing".to_owned())
            ),
        ]
    );
}

/// BigLoud as the voice graph plays it under `settings`, with the automatic
/// volume's `ride` or without.
fn voice_loudness(settings: &AppSettings, ride: bool) -> big_loud::LoudnessProcessor {
    let params = params(settings, false);
    let control = |name: &str| params[&format!("bigloud:{name}")] as f32;
    big_loud::LoudnessProcessor::new(
        48000.0,
        big_loud::LoudnessParams {
            amount: control("amount"),
            even: control("even"),
            ride,
            ceiling_db: control("ceiling_db"),
            mix: control("mix"),
            release_ms: control("release_ms"),
            limiter: control("limiter") > 0.5,
            ..Default::default()
        },
    )
}

/// `seconds` of a 200 Hz tone in syllables of 200 ms: one peaking at
/// `peak_dbfs`, one 6 dB lower and a pause, in turn.
fn syllables(seconds: u32, peak_dbfs: f32) -> impl Iterator<Item = f32> {
    let amplitude = 10_f32.powf(peak_dbfs / 20.0);
    (0..seconds * 48_000).map(move |n| {
        let share = [1.0, 0.5, 0.0][n as usize / 9_600 % 3];
        share * amplitude * ((n % 240) as f32 * std::f32::consts::TAU / 240.0).sin()
    })
}

fn rms_db(samples: &[f32]) -> f32 {
    10.0 * (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).log10()
}

/// A louder slider setting brings a soft and a loud voice closer to each
/// other, one from below and one from above; 0 leaves both.
#[test]
fn evening_out_meets_in_the_middle() {
    let added = |intensity: f32, peak_dbfs: f32| {
        let mut settings = AppSettings::default();
        settings.compressor.intensity = intensity;
        let mut loud = voice_loudness(&settings, false);
        let input: Vec<f32> = syllables(12, peak_dbfs).collect();
        let output: Vec<f32> = input
            .iter()
            .map(|&sample| loud.process_stereo(sample, sample).0)
            .collect();
        rms_db(&output[288_000..]) - rms_db(&input[288_000..])
    };
    let (mut soft, mut hot) = (0.0, 0.0);
    for intensity in [0.0, 0.1, 0.5] {
        let (now_soft, now_hot) = (added(intensity, -27.0), added(intensity, -3.0));
        if intensity == 0.0 {
            assert!(now_soft.abs() < 0.01 && now_hot.abs() < 0.01);
        } else {
            assert!(now_soft > soft + 1.0, "{intensity}: {now_soft} dB");
            assert!(now_hot < hot - 1.0, "{intensity}: {now_hot} dB");
        }
        (soft, hot) = (now_soft, now_hot);
    }
}

/// The level daemon's meter reads a voice before Even out, through what the
/// voice graph plays, limiter included, and a software volume after it.
#[test]
fn meter_reads_voice_before_evening_out() {
    for intensity in [0.0, 0.5, 1.0] {
        let mut settings = AppSettings::default();
        settings.compressor.intensity = intensity;
        let mut loud = voice_loudness(&settings, true);
        let mut undo =
            big_loud::EvenUndo::new(48000.0, super::even_share(settings.compressor) as f32);
        for (peak_dbfs, later_db) in [
            (-9.0_f32, 0.0_f32),
            (-21.0, 2.0),
            (-15.0, -2.0),
            (-27.0, 0.0),
        ] {
            let later = 10_f32.powf(later_db / 20.0);
            undo.set_later_volume(later);
            let peak = syllables(4, peak_dbfs)
                .map(|sample| {
                    let played = loud.process_stereo(sample, sample).0;
                    undo.set_lift_db(loud.even_lift_db().unwrap_or(0.0));
                    undo.process(played * later)
                })
                .skip(96_000)
                .fold(0.0_f32, |peak, heard| peak.max(heard.abs()));
            let heard_dbfs = 20.0 * peak.log10();
            assert!(
                (heard_dbfs - peak_dbfs - later_db).abs() < 0.5,
                "{intensity}: {peak_dbfs} read as {heard_dbfs}"
            );
        }
    }
}

/// A preset plays its points; Custom plays the points shaped by hand,
/// which stay while a preset plays; the automatic volume takes back what a
/// boost adds and never lifts a cut.
#[test]
fn equalizer_presets_custom_and_auto_volume() {
    let mut settings = AppSettings::default();
    settings.equalizer.enabled = true;
    let gains = |s: &AppSettings| -> Vec<f64> {
        let params = params(s, false);
        (1..=12)
            .map(|point| params[&format!("voiceeq:{point} gain")])
            .collect()
    };
    assert!(settings.equalizer.choose("voice_boost"));
    let preset = gains(&settings);
    assert!(
        preset.contains(&20.0) && preset.contains(&-10.0),
        "{preset:?}"
    );
    assert!(!settings.equalizer.choose(crate::config::CUSTOM_PRESET));
    let mut shaped = settings.equalizer.points.clone();
    shaped[2].gain = 7.0;
    settings.equalizer.shape(shaped.clone());
    assert!(settings.equalizer.choose("podcast"));
    assert!(settings.equalizer.choose(crate::config::CUSTOM_PRESET));
    assert_eq!(settings.equalizer.points, shaped);
    assert_eq!(params(&settings, false)["voiceeq:preamp"], 0.0);
    settings.equalizer.auto_volume = true;
    assert!(params(&settings, false)["voiceeq:preamp"] < 0.0);
    settings.equalizer.choose("bass_cut");
    assert_eq!(params(&settings, false)["voiceeq:preamp"], 0.0);
}

/// Maximum plays the Voice Isolator's graph only while it removes noise and
/// can run here, without the voice gate's ports it lacks; else DFN3's, so an
/// equalizer alone never runs the heaviest model.
#[test]
fn voice_isolator_plays_only_while_it_removes_noise() {
    let mut settings = AppSettings::default();
    settings.compressor.enabled = true;
    for model in [NoiseModel::VoiceIsolator, NoiseModel::VoiceIsolatorVulkan] {
        settings.noise_reduction.model = model;
        settings.noise_reduction.enabled = false;
        assert_eq!(every_microphone(&settings, None)["model"], "dfn3");
        settings.noise_reduction.enabled = true;
        let entry = every_microphone(&settings, None);
        if model.plugin_available() {
            assert_eq!(entry["model"], model.word());
            let voice: Vec<&String> = entry["params"]
                .as_object()
                .unwrap()
                .keys()
                .filter(|key| key.starts_with("voice:"))
                .collect();
            assert_eq!(
                voice,
                ["voice:Attenuation Limit (dB)", "voice:Pause in silence"]
            );
            assert_eq!(param(&entry, "voice:Attenuation Limit (dB)"), 100.0);
        } else {
            assert_eq!(entry["model"], "dfn3");
        }
    }
}
