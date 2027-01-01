//! The settings `set`, `render` and `microphone` write, by the names the
//! command line gives them, and how each value is checked and stored.

use std::process::ExitCode;

use biglinux_microphone::config::{
    AppSettings, EchoMode, NoiseModel, OutputChannelMode, SILENCE_DEPTH_MAX, VOICE_GATE_DEPTH_MAX,
    VOICE_SENSITIVITY_MAX,
};
use biglinux_microphone::services::voice_print;
use bigsound_core::microphone_chains as chain;
use bigsound_core::microphone_chains::Unready;

use super::exit_with_error;

/// Checks a value for the key of a name and stores it, or says on the error
/// line why not.
type Write = fn(&str, &str, &mut AppSettings) -> Result<(), ExitCode>;

/// One writable setting. `settings` already dumps the whole file for
/// anything a caller only needs to read: every key here is one a surface
/// drives.
pub(super) struct Key {
    pub(super) name: &'static str,
    /// Whether it sets a section of a microphone's own chain (see
    /// [`MicrophoneChain`](biglinux_microphone::config::MicrophoneChain)), and
    /// nothing else.
    pub(super) of_chain: bool,
    write: Write,
}

/// A key of the settings every microphone shares, or of the output filter's.
const fn shared(name: &'static str, write: Write) -> Key {
    Key {
        name,
        of_chain: false,
        write,
    }
}

const fn of_chain(name: &'static str, write: Write) -> Key {
    Key {
        name,
        of_chain: true,
        write,
    }
}

static KEYS: [Key; 28] = [
    shared(chain::SWITCH, |name, value, settings| {
        settings.set_microphone_enabled(on_or_off(name, value)?);
        Ok(())
    }),
    // The denoiser alone, so the equalizer (or any other effect) can run
    // without it. Enabling it lifts a master bypass; disabling it never
    // sets one, so the chain stays up for whatever else is on.
    of_chain(chain::DENOISER, |name, value, settings| {
        settings.noise_reduction.enabled = on_or_off(name, value)?;
        settings.mic_bypass &= !settings.noise_reduction.enabled;
        Ok(())
    }),
    // The plugin's silence expander depth, 0 off.
    shared("silence-gate", |name, value, settings| {
        let depth = fraction(name, value)? * f32::from(SILENCE_DEPTH_MAX);
        settings.noise_reduction.silence_depth = depth.round() as u8;
        Ok(())
    }),
    shared("silence-curve", |name, value, settings| {
        settings.noise_reduction.silence_curve_db = parse_silence_curve(name, value)?;
        Ok(())
    }),
    shared(chain::DFN3_POST_FILTER, |_, value, settings| {
        settings.noise_reduction.post_filter_beta = parsed(value, |v| (0.0..=1.0).contains(v))
            .ok_or_else(|| {
                exit_with_error("dfn-post-filter: finite beta in 0..1 (0 = off; test 0.02)")
            })?;
        Ok(())
    }),
    shared(chain::DFN3_SNR_GATE, |_, value, settings| {
        settings.noise_reduction.min_snr_override_db = if value == "auto" {
            None
        } else {
            let gate = parsed(value, |v| (-40.0..=0.0).contains(v)).ok_or_else(|| {
                exit_with_error("dfn-snr-gate: -40..0 dB or auto; AEC voice cap still applies")
            })?;
            Some(gate)
        };
        Ok(())
    }),
    shared(chain::DFN3_STARTUP_MUTE, |_, value, settings| {
        settings.noise_reduction.startup_mute_ms =
            parsed(value, |v| *v <= 1000).ok_or_else(|| {
                exit_with_error("dfn-startup-mute: 0..1000 ms; activation-only, requires reload")
            })?;
        Ok(())
    }),
    of_chain(chain::INTENSITY, |name, value, settings| {
        settings.noise_reduction.strength = fraction(name, value)?;
        Ok(())
    }),
    // As the denoiser, it lifts a master bypass when it turns on.
    of_chain(chain::ONLY_MY_VOICE, |name, value, settings| {
        let on = on_or_off(name, value)?;
        if on {
            voxlock_ready(name, value)?;
            settings.mic_bypass = false;
        }
        settings.noise_reduction.only_my_voice = on;
        Ok(())
    }),
    shared("voice-gate-depth", |name, value, settings| {
        settings.noise_reduction.voice_gate_depth_db =
            parsed(value, |depth| (1..=VOICE_GATE_DEPTH_MAX).contains(depth))
                .ok_or_else(|| exit_with_error(&format!("set {name}: 1..60 dB (60 mutes)")))?;
        Ok(())
    }),
    of_chain(chain::VOICE_SENSITIVITY, |name, value, settings| {
        settings.noise_reduction.voice_sensitivity =
            parsed(value, |level| (1..=VOICE_SENSITIVITY_MAX).contains(level)).ok_or_else(
                || {
                    exit_with_error(&format!(
                        "set {name}: 1 (sensitive) to 5 (strict), 3 is normal"
                    ))
                },
            )?;
        Ok(())
    }),
    of_chain(chain::PAUSE_IN_SILENCE, |name, value, settings| {
        settings.noise_reduction.pause_in_silence = on_or_off(name, value)?;
        Ok(())
    }),
    // `auto` records the rule: WirePlumber, which sees which device the
    // sound is going to, decides by it.
    shared(chain::ECHO, |name, value, settings| {
        let mode = EchoMode::parse(value).ok_or_else(|| {
            exit_with_error(&format!(
                "set {name}: `{value}` is not one of auto, on, off"
            ))
        })?;
        settings.echo_cancel.mode = mode;
        settings.mic_bypass &= mode == EchoMode::Never;
        Ok(())
    }),
    // The denoisers only: VoxLock keeps the voice of the microphone's owner.
    shared("output-model", |name, value, settings| {
        settings.output_filter.noise_reduction.model = NoiseModel::ALL
            .into_iter()
            .find(|model| model.word() == value && !model.is_voice_isolator())
            .ok_or_else(|| {
                exit_with_error(&format!(
                    "set {name}: `{value}` is not one of dfn3, dpdfnet"
                ))
            })?;
        Ok(())
    }),
    shared("output-intensity", |name, value, settings| {
        settings.output_filter.noise_reduction.strength = fraction(name, value)?;
        Ok(())
    }),
    shared("output-channels", |name, value, settings| {
        settings.output_filter.channel_mode = match value {
            "stereo" => OutputChannelMode::Stereo,
            "mono" => OutputChannelMode::Mono,
            _ => {
                return Err(exit_with_error(&format!(
                    "set {name}: `{value}` is not stereo or mono"
                )));
            }
        };
        Ok(())
    }),
    shared("output-filter-notice", |name, value, settings| {
        settings.ui.output_filter_notice = on_or_off(name, value)?;
        Ok(())
    }),
    shared("output-voices", |name, value, settings| {
        settings.output_filter.noise_reduction.enabled = on_or_off(name, value)?;
        Ok(())
    }),
    shared("equalizer", |name, value, settings| {
        settings.output_filter.equalizer.enabled = on_or_off(name, value)?;
        Ok(())
    }),
    of_chain(chain::MODEL, set_model),
    of_chain(chain::COMPRESSOR, |name, value, settings| {
        settings.compressor.enabled = on_or_off(name, value)?;
        Ok(())
    }),
    of_chain(chain::COMPRESSOR_INTENSITY, |name, value, settings| {
        settings.compressor.intensity = fraction(name, value)?;
        Ok(())
    }),
    // The only key that switches the microphone's equalizer on: writing a
    // curve or a preset leaves it as it was, so nobody gets an equalizer they
    // did not switch on.
    of_chain(chain::EQUALIZER, |name, value, settings| {
        settings.equalizer.enabled = on_or_off(name, value)?;
        settings.mic_bypass &= !settings.equalizer.enabled;
        Ok(())
    }),
    of_chain(chain::EQUALIZER_PRESET, |name, value, settings| {
        if settings.equalizer.choose(value) {
            Ok(())
        } else {
            Err(not_a_preset(name, value, true))
        }
    }),
    // Points shaped by hand are the person's own curve, which Custom plays.
    of_chain(chain::EQUALIZER_POINTS, |name, value, settings| {
        let points = chain::parse_points(value)
            .map_err(|why| exit_with_error(&format!("set {name}: {why}")))?;
        settings.equalizer.shape(points);
        Ok(())
    }),
    of_chain(chain::EQUALIZER_AUTO_VOLUME, |name, value, settings| {
        settings.equalizer.auto_volume = on_or_off(name, value)?;
        Ok(())
    }),
    of_chain(chain::EQUALIZER_AUTOMATIC, |name, value, settings| {
        settings.equalizer.automatic = on_or_off(name, value)?;
        Ok(())
    }),
    // Choosing a curve is asking to hear it: a preset that changed nothing
    // audible would read as a control that does not work.
    shared("eq-preset", |name, value, settings| {
        if !settings.output_filter.equalizer.choose(value) {
            return Err(not_a_preset(name, value, false));
        }
        settings.output_filter.equalizer.enabled = true;
        Ok(())
    }),
];

impl Key {
    /// The key named `name`; `command`, which was given it, says when there is
    /// none.
    fn named(command: &str, name: &str) -> Result<&'static Self, ExitCode> {
        KEYS.iter().find(|key| key.name == name).ok_or_else(|| {
            exit_with_error(&format!(
                "{command}: unknown key `{name}`. Keys: {}",
                key_names()
            ))
        })
    }

    /// Write `value` on `settings`; the error said.
    pub(super) fn set(&self, value: &str, settings: &mut AppSettings) -> Result<(), ExitCode> {
        (self.write)(self.name, value, settings)
    }
}

/// Every key's name, for a message.
pub(super) fn key_names() -> String {
    KEYS.each_ref().map(|key| key.name).join(", ")
}

/// The `<setting> <value>` pairs of `pairs`, which `command` takes, by
/// their keys.
pub(super) fn named_pairs<'a>(
    command: &str,
    pairs: &'a [String],
) -> Result<Vec<(&'static Key, &'a str)>, ExitCode> {
    let mut named = Vec::new();
    for pair in pairs.chunks(2) {
        let [name, value] = pair else {
            return Err(exit_with_error(&format!(
                "{command}: {} has no value",
                pair[0]
            )));
        };
        named.push((Key::named(command, name)?, value.as_str()));
    }
    Ok(named)
}

/// The microphone's model; the output filter keeps its own. Another model
/// brings its own voice sensitivity; the same one keeps the person's.
fn set_model(name: &str, value: &str, settings: &mut AppSettings) -> Result<(), ExitCode> {
    let Some(model) = NoiseModel::parse(value) else {
        let words = NoiseModel::ALL.map(NoiseModel::word).join(", ");
        return Err(exit_with_error(&format!(
            "set {name}: `{value}` is not one of {words}"
        )));
    };
    if model.is_voice_isolator() && !model.plugin_available() {
        let (plugin, _) = model.plugin_and_label();
        return Err(exit_with_error(&format!(
            "set {name}: {value} needs its plugin, {plugin}, and a processor that runs it"
        )));
    }
    if model == settings.noise_reduction.model {
        return Ok(());
    }
    if model == NoiseModel::VoiceIsolatorVulkan
        && let Err(error) = voice_isolator_gpu()
    {
        return Err(exit_with_error(&format!("set {name}: {error}")));
    }
    settings.noise_reduction.model = model;
    settings.noise_reduction.voice_sensitivity = model.voice_sensitivity();
    Ok(())
}

/// [`chain::voice_isolator_gpu`], asked once: a graphics driver may take
/// seconds to answer, and the answer on the scratch settings holds for the
/// change made under the lock.
fn voice_isolator_gpu() -> &'static Result<(), bigsound_core::Error> {
    static ANSWER: std::sync::OnceLock<Result<(), bigsound_core::Error>> =
        std::sync::OnceLock::new();
    ANSWER.get_or_init(chain::voice_isolator_gpu)
}

/// Whether Only my voice can be turned on here; else its refusal, told on
/// stderr by its cause, as the exit code that cause has (see
/// [`Unready`]).
fn voxlock_ready(name: &str, value: &str) -> Result<(), ExitCode> {
    let standing = voice_print::standing();
    let Some(unready) = standing.unready() else {
        return Ok(());
    };
    let why = match unready {
        Unready::NotInstalled => "the voxlock-native package is not installed".to_owned(),
        Unready::NotRealtime => match (standing.cpu_seconds_per_minute, standing.error) {
            (Some(cost), _) => format!(
                "this computer takes {cost:.1} s of processing per minute of sound, over the {:.0} s that keep up with a microphone",
                standing.realtime_limit
            ),
            (None, error) => format!(
                "this computer could not be measured: {}",
                error.unwrap_or_default()
            ),
        },
        Unready::NoVoice => {
            "no voice is recorded; run voice-print record <microphone> first".to_owned()
        }
    };
    Err(super::exit_with(
        unready.exit_code(),
        &format!("set {name} {value}: {}: {why}", unready.cause()),
    ))
}

/// The per-frequency silence floor, as comma-separated dB anchors. Empty,
/// `off` or `none` clears it.
fn parse_silence_curve(name: &str, value: &str) -> Result<Option<[f32; 10]>, ExitCode> {
    use biglinux_microphone::config::{SILENCE_ANCHOR_SENTINEL, SILENCE_ANCHORS};
    const _: () = assert!(SILENCE_ANCHORS == 10, "return type tracks SILENCE_ANCHORS");
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed == "off" || trimmed == "none" {
        return Ok(None);
    }
    let parsed: Result<Vec<f32>, _> = trimmed
        .split(',')
        .map(|p| p.trim().parse::<f32>())
        .collect();
    let Ok(vals) = parsed else {
        return Err(exit_with_error(&format!(
            "set {name}: `{value}` is not numbers"
        )));
    };
    if vals.len() != SILENCE_ANCHORS {
        return Err(exit_with_error(&format!(
            "set {name}: expected {SILENCE_ANCHORS} comma-separated dB values (or empty to clear)"
        )));
    }
    if vals.iter().any(|v| !v.is_finite()) {
        return Err(exit_with_error(&format!(
            "set {name}: values must be finite"
        )));
    }
    let mut curve = [SILENCE_ANCHOR_SENTINEL as f32; SILENCE_ANCHORS];
    for (dst, v) in curve.iter_mut().zip(vals) {
        *dst = v.clamp(SILENCE_ANCHOR_SENTINEL as f32, 0.0);
    }
    Ok(Some(curve))
}

/// A preset that `name` does not take: none by that name, or Custom before
/// a curve was shaped; the names listed include Custom where `shaped`, the
/// equalizer a person shapes.
fn not_a_preset(name: &str, value: &str, shaped: bool) -> ExitCode {
    let custom = biglinux_microphone::config::CUSTOM_PRESET;
    let why = if value == custom {
        "no curve was shaped yet".to_owned()
    } else {
        let names: Vec<&str> = biglinux_microphone::config::eq_preset_ids()
            .into_iter()
            .filter(|id| shaped || *id != custom)
            .collect();
        format!("`{value}` is not one of {}", names.join(", "))
    };
    exit_with_error(&format!("set {name}: {why}"))
}

/// `value` as a number `fits` takes.
fn parsed<T: std::str::FromStr>(value: &str, fits: impl Fn(&T) -> bool) -> Option<T> {
    value.parse().ok().filter(fits)
}

fn on_or_off(name: &str, value: &str) -> Result<bool, ExitCode> {
    match value {
        "on" | "true" | "1" => Ok(true),
        "off" | "false" | "0" => Ok(false),
        _ => Err(exit_with_error(&format!(
            "set {name}: `{value}` is not on or off"
        ))),
    }
}

/// A percentage on the command line, as the surfaces show it, as the
/// 0.0..=1.0 the settings store.
fn fraction(name: &str, value: &str) -> Result<f32, ExitCode> {
    parsed(value, |percent: &f32| (0.0..=100.0).contains(percent))
        .map(|percent| percent / 100.0)
        .ok_or_else(|| {
            exit_with_error(&format!(
                "set {name}: `{value}` is not a percentage from 0 to 100"
            ))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(name: &str, value: &str, settings: &mut AppSettings) -> bool {
        let key = Key::named("set", name).expect("a key set takes");
        key.set(value, settings).is_ok()
    }

    /// Oracle: the settings' defaults, which the values BigSound restores
    /// must land on.
    #[test]
    fn dfn3_recommended_restores_defaults() {
        let mut settings = AppSettings::default();
        settings.noise_reduction.min_snr_override_db = Some(-10.0);
        settings.noise_reduction.post_filter_beta = 0.02;
        settings.noise_reduction.startup_mute_ms = 0;
        for (name, value) in chain::DFN3_RECOMMENDED {
            assert!(set(name, value, &mut settings), "{name}");
        }
        assert!(!settings.noise_reduction.dfn3_tuned());
    }

    /// Voice Isolator is for microphones only; programs keep the two models
    /// docs/microphone/cli.md names.
    #[test]
    fn output_takes_program_models() {
        let mut settings = AppSettings::default();
        for (value, taken) in [
            ("dpdfnet", true),
            ("dfn3", true),
            ("voice-isolator", false),
            ("voice-isolator-vulkan", false),
        ] {
            assert_eq!(set("output-model", value, &mut settings), taken, "{value}");
        }
        assert_eq!(
            settings.output_filter.noise_reduction.model,
            NoiseModel::Dfn3
        );
    }
}
