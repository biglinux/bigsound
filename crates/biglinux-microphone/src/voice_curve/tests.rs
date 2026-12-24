use super::*;

const DT: f64 = 0.05;
/// The speech a pass learns a timbre from.
const TIMBRE_S: f64 = RECOGNIZED_AFTER_S + 1.0;

/// The mean voice through a microphone that adds `color` dB to each band.
fn voice(color: impl Fn(usize) -> f64) -> Vec<f32> {
    let mut bands = vec![-80.0; 30];
    for band in 0..BANDS {
        bands[FIRST_BAND + band] = (model::MEAN_DB[band] - 30.0 + color(band)) as f32;
    }
    bands
}

fn applied(chain: Option<&AppSettings>) -> Applied {
    Applied::of(chain, &AnalyzerConfig::default())
}

fn speak(curve: &mut VoiceCurve, bands: &[f32], through: &Applied, seconds: f64) {
    for _ in 0..(seconds / DT).round() as usize {
        curve.hear(bands, through, 0.0, DT);
    }
}

/// A boom of 7 dB around 200 Hz, as a microphone too near the mouth adds.
fn boom(band: usize) -> f64 {
    [4.0, 7.0, 7.0, 4.0].get(band).copied().unwrap_or(0.0)
}

fn learned(color: impl Fn(usize) -> f64) -> VoiceCurve {
    let mut curve = VoiceCurve::default();
    speak(&mut curve, &voice(color), &applied(None), 61.0);
    assert!(curve.settle());
    curve
}

#[test]
fn boomy_microphone_cut_mean_voice_kept() {
    assert_eq!(learned(|_| 0.0).gains, Some([0.0; POINTS]));
    let [low, body, _, _, _, _, _, high, _] = learned(boom).gains.unwrap();
    assert!(low.min(body) < -1.0, "{low} {body}");
    assert!(high.abs() < 1.0, "{high}");
}

#[test]
fn gains_stay_in_limits() {
    for sign in [-40.0, 40.0] {
        let gains = learned(|band| sign * (band as f64 / 3.0).sin())
            .gains
            .unwrap();
        assert!(
            gains.iter().all(|gain| (-6.0..=3.0).contains(gain)),
            "{gains:?}"
        );
    }
}

#[test]
fn short_speech_plays_nothing() {
    let mut curve = VoiceCurve::default();
    speak(&mut curve, &voice(boom), &applied(None), 50.0);
    assert!(!curve.settle());
    assert_eq!(curve.points(), None);
}

/// Hearing the voice through the curve it plays teaches nothing new: the
/// correction does not grow on itself.
#[test]
fn own_curve_not_learned_twice() {
    let mut curve = learned(boom);
    let playing = curve.gains;
    let mut chain = AppSettings::default();
    chain.equalizer.enabled = true;
    chain.equalizer.points = curve.points().unwrap();
    let through = applied(Some(&chain));
    let heard = voice(|band| boom(band) + through.0[band]);
    speak(&mut curve, &heard, &through, 1200.0);
    assert!(!curve.settle());
    assert_eq!(curve.gains, playing);
}

/// The person's own choices win, and a curve alone loads no filter.
#[test]
fn person_choices_win() {
    let voice = VoiceCurves {
        direct: learned(boom),
        ..VoiceCurves::default()
    };
    let curves = Curves(BTreeMap::from([("mic::front".to_owned(), voice)]));
    let settings = AppSettings::default();
    let played = curves.over("mic::front", &settings).unwrap();
    assert!(played.equalizer.shapes_anything());
    assert_eq!(curves.over("other", &settings), None);
    let changes: [fn(&mut AppSettings); 4] = [
        |settings| settings.equalizer.automatic = false,
        |settings| settings.equalizer.enabled = true,
        |settings| settings.mic_bypass = true,
        |settings| {
            settings.noise_reduction.enabled = false;
            settings.compressor.enabled = false;
        },
    ];
    for (index, change) in changes.iter().enumerate() {
        let mut chosen = settings.clone();
        change(&mut chosen);
        assert_eq!(curves.over("mic::front", &chosen), None, "{index}");
    }
}

/// Each path to the microphone plays the curve learned on it.
#[test]
fn canceler_plays_its_own_curve() {
    let voice = VoiceCurves {
        direct: learned(|_| 0.0),
        canceled: learned(boom),
        ..VoiceCurves::default()
    };
    let curves = Curves(BTreeMap::from([("mic".to_owned(), voice.clone())]));
    let played = curves.over("mic", &AppSettings::default()).unwrap();
    let entry = crate::pipeline::capture::every_microphone(&played, None);
    let body = "voiceeq:4 gain";
    assert_eq!(entry["params"][body], 0.0);
    let cut = voice.canceled.gains.unwrap()[1];
    assert!(cut < 0.0);
    assert_eq!(entry["canceller"][body], cut);
}

/// Guards: persisted format: a curve kept reads back as it was.
#[test]
fn curve_round_trips() {
    let curve = learned(boom);
    let text = serde_json::to_string(&curve).unwrap();
    assert_eq!(serde_json::from_str::<VoiceCurve>(&text).unwrap(), curve);
}

/// The person's microphone turned down is still the person; another voice,
/// and one too far under, is not. Each case is one window of quieter speech.
#[test]
fn quieter_voice_recognized_by_timbre() {
    let through = applied(None);
    let other = |band: usize| if band < BANDS / 2 { 4.0 } else { -4.0 };
    for (name, color, down_db, expected) in [
        ("turned down", None, 12.0, true),
        ("somebody else", Some(other), 12.0, false),
        ("too far under", None, 35.0, false),
    ] {
        let mut curve = learned(boom);
        let quieter = voice(|band| boom(band) + color.map_or(0.0, |color| color(band)) - down_db);
        let recognized = (0..=(COMPARED_EVERY_S / DT).ceil() as usize)
            .any(|_| curve.hear_quieter(&quieter, &through, 0.0, DT));
        assert_eq!(recognized, expected, "{name}");
    }
}

/// The person speaking near their level ends the quieter speech before it:
/// soft words scattered over an hour are no microphone turned down.
#[test]
fn scattered_soft_words_recognize_nobody() {
    let through = applied(None);
    let mut curve = learned(boom);
    let soft = voice(|band| boom(band) - 12.0);
    for _ in 0..20 {
        for _ in 0..(COMPARED_EVERY_S / DT / 2.0) as usize {
            assert!(!curve.hear_quieter(&soft, &through, 0.0, DT));
        }
        speak(&mut curve, &voice(boom), &through, 1.0);
    }
}

/// A file from before the timbre was kept still gives its gains.
#[test]
fn curve_without_timbre_loads() {
    let mut kept = serde_json::to_value(learned(boom)).unwrap();
    kept.as_object_mut().unwrap().remove("timbre");
    let curve: VoiceCurve = serde_json::from_value(kept).unwrap();
    assert_eq!(curve.gains, learned(boom).gains);
}

/// Guards: data loss: once the person was asked to speak, somebody else who
/// uses the microphone for an hour does not take their timbre over, while the
/// person's own speech still refines it.
#[test]
fn enrolled_timbre_refuses_others() {
    let through = applied(None);
    let mut curve = VoiceCurve {
        enrolled: true,
        ..VoiceCurve::default()
    };
    for _ in 0..(TIMBRE_S / DT) as usize {
        curve.timbre.hear_plain(&voice(boom), 0.0, DT);
    }
    let person = curve.timbre.clone();
    let other = |band: usize| if band < BANDS / 2 { 4.0 } else { -4.0 };
    speak(
        &mut curve,
        &voice(|band| boom(band) + other(band)),
        &through,
        3600.0,
    );
    assert_eq!(curve.timbre, person);
    speak(&mut curve, &voice(boom), &through, 60.0);
    assert!(curve.timbre.seconds() > person.seconds());
}
