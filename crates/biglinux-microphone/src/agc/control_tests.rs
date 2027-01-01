use super::*;

const DT: f64 = 0.05;
fn peak(i: usize, high: f64) -> f64 {
    high + [-6.0, -3.0, 0.0, -3.0][(i / 3) % 4]
}

fn tick(c: &mut PassController, input_at_unity: f64) -> ControlStep {
    let step = c.observe(input_at_unity + c.applied_db, DT).unwrap();
    if let Some(v) = step.requested_volume {
        c.acknowledge_volume(v, v).unwrap();
    }
    step
}
fn background(c: &mut PassController, floor_at_unity: f64) {
    for _ in 0..40 {
        tick(c, floor_at_unity);
    }
}

/// Like `tick`, but the converter cannot report above full scale, which is what
/// makes a crest a crest rather than an unbounded number.
fn tick_clipped(c: &mut PassController, input_at_unity: f64) -> ControlStep {
    let step = c
        .observe((input_at_unity + c.applied_db).min(0.0), DT)
        .unwrap();
    if let Some(v) = step.requested_volume {
        c.acknowledge_volume(v, v).unwrap();
    }
    step
}

#[test]
fn cubic_mapping_round_trips_300_percent() {
    for db in [-40.0, -18.06, -6.0, 0.0, 6.0, 20.0, MAX_VOL_DB] {
        assert!((wpctl_to_db(db_to_wpctl(db)) - db).abs() < 1e-4);
    }
    assert!((wpctl_to_db(0.5) + 18.0618).abs() < 0.001);
    assert!((db_to_wpctl(MAX_VOL_DB) - 3.0).abs() < f32::EPSILON);
}

#[test]
fn quiet_mic_reaches_comfort_zone() {
    let mut c = PassController::new(1.0, -12.0, Some(-50.0)).unwrap();
    background(&mut c, -95.0);
    for i in 0..3000 {
        tick(&mut c, peak(i, -32.0));
    }
    let output_reference = -32.0 + c.applied_db;
    assert!(
        (-16.6..=-7.4).contains(&output_reference),
        "{output_reference}"
    );
    assert!(c.applied_volume() > 1.5);
}

#[test]
fn mic_at_thirty_percent_rises() {
    // The live reproduction: volume at 30%, target -6 dBFS, speech 45 dB below it
    // over a -69 dBFS floor. A controller that sits at +0.0 dB here never helps.
    let mut c = PassController::new(0.3, -6.0, None).unwrap();
    background(&mut c, -69.0);
    for i in 0..4000 {
        tick(&mut c, peak(i, -51.0));
    }
    assert!(c.applied_volume() > 0.3, "volume {}", c.applied_volume());
    assert!(c.applied_db > 10.0, "gain {}", c.applied_db);
}

#[test]
fn occasional_crest_keeps_level() {
    // A knock on the desk once a second is not the speaking level. With an
    // instant attack and a frozen envelope it becomes one, and the controller
    // then turns the microphone down to put the knock at the target.
    let mut c = PassController::new(1.0, -12.0, None).unwrap();
    for _ in 0..40 {
        tick_clipped(&mut c, -60.0);
    }
    for i in 0..8000 {
        let crest = if i % 20 == 0 { 12.0 } else { 0.0 };
        tick_clipped(&mut c, peak(i, -30.0) + crest);
    }
    let speech_dbfs = -30.0 + c.applied_db;
    assert!(
        (-20.0..-6.0).contains(&speech_dbfs),
        "speech ended at {speech_dbfs} dBFS"
    );
    assert!(
        c.applied_volume() > 1.0,
        "turned it down to {}",
        c.applied_volume()
    );
}

#[test]
fn weak_mic_reaches_300_percent() {
    let mut c = PassController::new(1.0, -12.0, Some(-50.0)).unwrap();
    background(&mut c, -105.0);
    for i in 0..4000 {
        tick(&mut c, peak(i, -48.0));
    }
    assert!((c.applied_volume() - 3.0).abs() < f32::EPSILON);
    assert!(c.policy.current_gain_db() <= MAX_VOL_DB + 1e-6);
}

#[test]
fn startup_never_jumps_volume() {
    for volume in [0.0, 0.1, 0.3, 1.0, 3.0] {
        let mut c = PassController::new(volume, -12.0, Some(-50.0)).unwrap();
        for _ in 0..400 {
            let step = c.observe(-70.0, DT).unwrap();
            assert!(step.requested_volume.is_none());
        }
        assert_eq!(c.applied_volume(), volume);
    }
}

#[test]
fn high_start_reduces_without_vad() {
    let mut c = PassController::new(3.0, -12.0, Some(-50.0)).unwrap();
    let before = c.applied_db;
    for _ in 0..40 {
        tick(&mut c, 5.0);
    }
    assert!(before - c.applied_db > 20.0);
    // Peak safety acted on its own. A level that loud, and that steady, is not
    // somebody speaking, so nothing here may authorize a boost either.
    assert_eq!(c.observe(5.0, DT).unwrap().features.speech_probability, 0.0);
}

#[test]
fn readback_fault_never_assumes_gain() {
    let mut c = PassController::new(1.0, -12.0, Some(-50.0)).unwrap();
    c.actuator_fault();
    for i in 0..400 {
        let step = c.observe(peak(i, 30.0), DT).unwrap();
        assert_eq!(step.decision.state, "actuator_fault");
        assert!(step.requested_volume.is_none());
    }
    assert_eq!(c.applied_volume(), 1.0);
}

#[test]
fn coarse_readback_keeps_boosting() {
    let mut c = PassController::new(1.0, -12.0, Some(-50.0)).unwrap();
    background(&mut c, -100.0);
    for i in 0..4000 {
        let step = c.observe(peak(i, -48.0) + c.applied_db, DT).unwrap();
        if let Some(requested) = step.requested_volume {
            let coarse = ((requested * 10.0).round() / 10.0).clamp(0.1, 3.0);
            c.acknowledge_volume(requested, coarse).unwrap();
        }
    }
    assert!((c.applied_volume() - 3.0).abs() < f32::EPSILON);
}

#[test]
fn maximum_request_sent_once() {
    let mut c = PassController::new(1.0, -12.0, Some(-50.0)).unwrap();
    background(&mut c, -100.0);
    let mut late_requests = 0;
    for i in 0..4000 {
        let step = c.observe(peak(i, -48.0) + c.applied_db, DT).unwrap();
        if let Some(requested) = step.requested_volume {
            if i > 3000 {
                late_requests += 1;
            }
            c.acknowledge_volume(requested, requested.min(1.5)).unwrap();
        }
    }
    assert_eq!(late_requests, 0);
    assert_eq!(c.applied_volume(), 1.5);
}

#[test]
fn pending_steps_survive_write_coalescing() {
    let mut c = PassController::new(1.0, -12.0, Some(-50.0)).unwrap();
    background(&mut c, -100.0);
    for i in 0..4000 {
        let step = c.observe(peak(i, -48.0) + c.applied_db, DT).unwrap();
        if i % 4 == 0
            && let Some(v) = step.requested_volume
        {
            c.acknowledge_volume(v, v).unwrap();
        }
    }
    assert_eq!(c.applied_volume(), 3.0);
}

#[test]
fn invalid_volume_refused_readback_quantized() {
    for bad in [f32::NAN, f32::INFINITY, -0.1, 3.1] {
        assert!(PassController::new(bad, -12.0, Some(-50.0)).is_err());
    }
    assert!(!volume_changed(0.21, 0.21));
    assert!(volume_changed(0.22, 0.21));
}

#[test]
fn moved_channel_told_from_rounding() {
    let (left_low, left_lower) = ([0.6, 1.0], [0.4, 1.0]);
    assert!(balance_changed(Some(&left_lower), Some(&left_low)));
    assert!(balance_changed(Some(&[1.0, 0.6]), Some(&left_low)));
    assert!(balance_changed(None, Some(&left_low)));
    assert!(balance_changed(Some(&left_low), None));
    // A write rounds each channel apart, and a hundredth passes for level.
    assert!(!balance_changed(Some(&[0.605, 1.0]), Some(&left_low)));
    assert!(!balance_changed(Some(&[0.985, 1.0]), None));
    assert!(!balance_changed(None, None));
}

#[test]
fn censored_quiet_start_never_jumps() {
    let mut c = PassController::new(0.3, -12.0, Some(-50.0)).unwrap();
    background(&mut c, -95.0); // Measured noise < -120 dBFS at the initial volume.
    assert_eq!(c.applied_volume(), 0.3);
    for i in 0..4000 {
        // Natural word gaps expose the changing raw noise floor as gain rises.
        tick(&mut c, if i % 80 > 65 { -95.0 } else { peak(i, -32.0) });
    }
    assert!((-16.6..=-7.4).contains(&(-32.0 + c.applied_db)));
    assert!(c.applied_volume() > 1.5);
}

#[test]
fn hiss_vetoes_boost_only_when_heard() {
    // Measured on this project's own hardware: a webcam converter hisses at
    // -39 dBFS raw while the chain delivers digital silence. Judging the boost
    // on the raw floor blocks the level on every microphone with a noisy
    // converter, so the veto has to follow the noise somebody can hear.
    let speak = |c: &mut PassController| {
        background(c, -60.0);
        for i in 0..4000 {
            tick(c, peak(i, -30.0));
        }
    };
    let mut vetoed = PassController::new(1.0, -12.0, Some(-50.0)).unwrap();
    speak(&mut vetoed);
    let mut delivered_clean = PassController::new(1.0, -12.0, None).unwrap();
    speak(&mut delivered_clean);
    // The ceiling sits 10 dB over the hiss.
    assert!(vetoed.applied_db <= 10.0, "vetoed {}", vetoed.applied_db);
    assert!(
        delivered_clean.applied_db > 12.0,
        "clean {}",
        delivered_clean.applied_db
    );
}

#[test]
fn opposite_direction_ack_is_foreign() {
    let mut c = PassController::new(1.0, -12.0, None).unwrap();
    assert!(c.acknowledge_volume(1.1, 0.9).is_err());
    assert!(c.faulted);
}

/// Speech whose syllables are a frame long, with two frames of silence
/// between them, still brings the volume up: a gap between words keeps the
/// speech heard before it, and the volume moves only on the syllables.
#[test]
fn choppy_speech_moves_the_volume() {
    let mut c = PassController::new(0.3, -18.0, Some(-50.0)).unwrap();
    background(&mut c, -95.0);
    let before = c.applied_db;
    for i in 0..600 {
        let syllable = i % 3 == 0;
        let at = c.applied_db;
        let step = tick(&mut c, if syllable { peak(i, -45.0) } else { -95.0 });
        if !syllable {
            assert_eq!(step.decision.state, "voice_pause");
            assert!((c.applied_db - at).abs() < 1e-9, "a pause moved the volume");
        }
    }
    assert!(c.applied_db - before > 6.0, "{before} -> {}", c.applied_db);
}

/// Guards: regression: the volume moves only while a voice is heard. A pass
/// lifting a weak microphone holds still through a pause, where the voice
/// gate leaves the meter at its floor, instead of walking on toward the
/// target.
#[test]
fn pauses_hold_the_volume() {
    let mut c = PassController::new(0.3, -18.0, Some(-50.0)).unwrap();
    background(&mut c, -95.0);
    for i in 0..60 {
        tick(&mut c, peak(i, -45.0));
    }
    let before = c.applied_db;
    for _ in 0..60 {
        tick(&mut c, -95.0);
    }
    assert!(
        (c.applied_db - before).abs() < 1e-9,
        "{before} -> {}",
        c.applied_db
    );
}

/// Guards: regression: a pause while the volume still climbs toward a quiet
/// voice leaves the walk unfinished, so a pass waits for more voice instead of
/// settling short of it.
#[test]
fn walk_outlasts_pause() {
    let mut c = PassController::new(0.3, -18.0, Some(-50.0)).unwrap();
    background(&mut c, -95.0);
    for i in 0..60 {
        tick(&mut c, peak(i, -45.0));
    }
    let pause = tick(&mut c, -95.0);
    assert!(pause.paused && pause.walking, "{}", pause.decision.state);
    let mut i = 60;
    while tick(&mut c, peak(i, -45.0)).walking {
        i += 1;
        assert!(i < 2000, "the walk never ended at {} dB", c.applied_db);
    }
    assert!(
        !tick(&mut c, -95.0).walking,
        "a reached level still walking"
    );
}

/// Guards: regression: a dip between loud words, cut by the peak the meter
/// still holds, is no voice the pass measures.
#[test]
fn dip_under_loud_voice_unheard() {
    let mut c = PassController::new(1.0, -12.0, None).unwrap();
    background(&mut c, -118.0);
    let mut cut_dips = 0;
    for word in 0..20 {
        for i in 0..10 {
            tick(&mut c, peak(word * 10 + i, -4.0));
        }
        // The first word builds the voice's level a dip is measured under.
        let dip = tick(&mut c, -40.0);
        if word > 0 {
            assert!(dip.paused && !dip.voiced(), "word {word}");
            cut_dips += usize::from(dip.decision.state == "peak_safety");
        }
    }
    assert!(cut_dips > 0, "no dip met the peak guard");
}

/// Guards: regression: sentences whose peaks sit near full scale, each ending
/// in the voice gate's fade to digital silence, are only ever turned down, and
/// end with the loudest frame in the meter's Good zone.
#[test]
fn loud_voice_never_raised() {
    let target = f64::from(crate::config::CALIBRATION_TARGET_DBFS);
    let mut c = PassController::new(1.0, target, None).unwrap();
    background(&mut c, -118.0);
    // The voice gate's release as the pass metered it behind the noise filter.
    let fade = [
        -20.0, -45.0, -85.0, -88.0, -90.0, -92.0, -95.0, -100.0, -105.0, -108.0, -112.0, -115.0,
        -117.0,
    ];
    for sentence in 0..6 {
        let mut frames = Vec::new();
        for word in 0..4 {
            frames.extend((0..10).map(|i| peak(word * 10 + i, -4.0)));
            frames.extend([-40.0, -70.0, -40.0]);
        }
        frames.extend(fade);
        frames.extend([-130.0; 20]);
        for (i, input) in frames.into_iter().enumerate() {
            let before = c.applied_db;
            tick(&mut c, input);
            assert!(
                c.applied_db <= before + 1e-9,
                "sentence {sentence} frame {i}: {before:.2} -> {:.2} dB",
                c.applied_db
            );
        }
    }
    let loudest = -4.0 + c.applied_db;
    assert!(
        loudest <= bigsound_audio::ALMOST_TOO_LOUD_DBFS,
        "loudest frame at {loudest:.2} dBFS"
    );
}

/// The ride brings the voice to its loudness before PipeWire's part of the
/// volume, so a soft voice takes a pass to 100% and no further.
#[test]
fn ride_bounds_pass_at_full_volume() {
    let mut c = PassController::new(0.6, -12.0, None).unwrap();
    c.stay_under_the_ride();
    background(&mut c, -100.0);
    for i in 0..4000 {
        tick(&mut c, peak(i, -48.0));
    }
    assert_eq!(c.applied_volume(), 1.0);
}
