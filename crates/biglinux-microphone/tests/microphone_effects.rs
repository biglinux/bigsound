//! What each microphone effect's switch changes in the chain's controls, and
//! what it leaves alone.
use biglinux_microphone::config::{AppSettings, EchoMode, GainSafety, NoiseModel};
use biglinux_microphone::pipeline::capture::params;
use biglinux_microphone::pipeline::{ai_node_in_mic_chain, mic_chain_wanted};

#[test]
fn standalone_compressor_keeps_denoiser_off() {
    for model in NoiseModel::ALL {
        for denoise in [false, true] {
            for compressor in [false, true] {
                let mut settings = AppSettings::default();
                settings.noise_reduction.model = model;
                settings.noise_reduction.enabled = denoise;
                settings.compressor.enabled = compressor;
                assert_eq!(ai_node_in_mic_chain(&settings), denoise);
                let controls = params(&settings, ai_node_in_mic_chain(&settings));
                assert_eq!(
                    controls["voice:Attenuation Limit (dB)"] > 0.0,
                    denoise,
                    "{model:?}"
                );
                assert_eq!(controls["bigloud:even"] > 0.0, compressor);
            }
        }
    }
}

#[test]
fn default_protection_limits_under_full_scale() {
    let mic = params(&AppSettings::default(), true);
    assert_eq!(mic["bigloud:limiter"], 1.0);
    assert_eq!(mic["bigloud:ceiling_db"], -1.0);
}

#[test]
fn expert_opt_out_turns_limiter_off() {
    let settings = AppSettings {
        gain_safety: GainSafety::Unrestricted,
        ..AppSettings::default()
    };
    assert_eq!(params(&settings, true)["bigloud:limiter"], 0.0);
}

#[test]
fn pause_resume_keeps_selected_effects() {
    let mut settings = AppSettings::default();
    settings.compressor.enabled = true;
    settings.equalizer.enabled = true;
    settings.echo_cancel.mode = EchoMode::Automatic;
    let original = settings.clone();
    settings.set_microphone_enabled(false);
    assert!(!mic_chain_wanted(&settings));
    assert!(settings.compressor.enabled);
    assert_eq!(settings.echo_cancel.mode, EchoMode::Automatic);
    let runtime = settings.runtime_settings();
    assert_eq!(runtime.echo_cancel.mode, EchoMode::Never);
    settings.set_microphone_enabled(true);
    assert_eq!(settings, original);
}
