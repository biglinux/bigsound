use super::*;

const DT: f64 = 0.05;
fn peak(i: usize, high: f64) -> f64 {
    high + [-6.0, -3.0, 0.0, -3.0][(i / 3) % 4]
}

fn tick(c: &mut SourceController, input_at_unity: f64) -> ControlStep {
    let step = c
        .observe(input_at_unity + c.applied_db(), DT, false, true)
        .unwrap();
    if let Some(v) = step.requested_volume {
        c.acknowledge_volume(v, v).unwrap();
    }
    step
}
fn background(c: &mut SourceController, floor_at_unity: f64) {
    for _ in 0..40 {
        tick(c, floor_at_unity);
    }
}

/// Like `tick`, but the converter cannot report above full scale, which is what
/// makes a crest a crest rather than an unbounded number.
fn tick_clipped(c: &mut SourceController, input_at_unity: f64) -> ControlStep {
    let step = c
        .observe((input_at_unity + c.applied_db()).min(0.0), DT, false, true)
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
    let mut c = SourceController::new(1.0, -12.0, Some(-50.0)).unwrap();
    background(&mut c, -95.0);
    for i in 0..3000 {
        tick(&mut c, peak(i, -32.0));
    }
    let output_reference = -32.0 + c.applied_db();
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
    let mut c = SourceController::new(0.3, -6.0, None).unwrap();
    background(&mut c, -69.0);
    for i in 0..4000 {
        tick(&mut c, peak(i, -51.0));
    }
    assert!(c.applied_volume() > 0.3, "volume {}", c.applied_volume());
    assert!(c.applied_db() > 10.0, "gain {}", c.applied_db());
}

#[test]
fn calibrated_volume_keeps_daemon_driving() {
    // The pass writes the volume itself, so the daemon sees a volume it did not
    // ask for; manual ownership latches with no expiry, but a volume the
    // calibration window already licenses is not somebody taking the wheel.
    let mut c = SourceController::new(1.0, -12.0, None).unwrap();
    c.set_window(0.9, 1.6);
    assert!(
        !c.external_volume_change(1.42).unwrap(),
        "a licensed volume latched"
    );
    background(&mut c, -80.0);
    let mut tracked = 0;
    for i in 0..400 {
        if tick(&mut c, peak(i, -30.0)).decision.state == "tracking_speech" {
            tracked += 1;
        }
    }
    assert!(
        tracked > 0,
        "the controller stayed frozen after a calibration"
    );

    // Outside it there is no evidence, and whoever went there keeps the wheel.
    assert!(
        c.external_volume_change(2.8).unwrap(),
        "an unlicensed volume did not latch"
    );
    for i in 0..400 {
        assert_eq!(tick(&mut c, peak(i, -30.0)).decision.state, "manual_hold");
    }
}

#[test]
fn out_of_range_level_returns_promptly() {
    // Reported: switching the automatic level on, or moving the two ends, did
    // nothing at all. Writes only ever happened while tracking trusted speech,
    // so a range the person had just drawn sat there being broken until they
    // talked, indistinguishable from a switch wired to nothing.
    let mut c = SourceController::new(2.5, -12.0, None).unwrap();
    c.set_window(1.0, 1.6);
    let step = c.observe(-120.0, DT, false, true).unwrap();
    let requested = step
        .requested_volume
        .expect("silence left the level out of range");
    assert!((1.0..=1.6).contains(&requested), "asked for {requested}");

    // Once inside, silence asks for nothing more.
    c.acknowledge_volume(requested, requested).unwrap();
    for _ in 0..20 {
        assert!(
            c.observe(-120.0, DT, false, true)
                .unwrap()
                .requested_volume
                .is_none()
        );
    }
}

#[test]
fn foreign_voice_moves_nothing() {
    // The daemon's answer to a talker in the next room and to the room itself:
    // the calibration measured what this person's voice looks like, and a frame
    // that cannot be it is evidence about nobody. It still teaches the floor,
    // since it is part of the room; it simply never counts as speech.
    let mut c = SourceController::new(1.0, -12.0, None).unwrap();
    background(&mut c, -80.0);
    for i in 0..400 {
        let step = c
            .observe(peak(i, -30.0) + c.applied_db(), DT, false, false)
            .unwrap();
        assert_eq!(step.features.speech_probability, 0.0);
        assert!(
            step.requested_volume.is_none(),
            "an inadmissible frame moved the volume"
        );
    }
    // The same signal, admitted, is the voice this controller exists for.
    let mut voiced = 0;
    for i in 0..400 {
        if tick(&mut c, peak(i, -30.0)).features.speech_probability > 0.0 {
            voiced += 1;
        }
    }
    assert!(voiced > 100, "only {voiced} of 400 admitted frames counted");
}

#[test]
fn occasional_crest_keeps_level() {
    // A knock on the desk once a second is not the speaking level. With an
    // instant attack and a frozen envelope it becomes one, and the controller
    // then turns the microphone down to put the knock at the target.
    let mut c = SourceController::new(1.0, -12.0, None).unwrap();
    for _ in 0..40 {
        tick_clipped(&mut c, -60.0);
    }
    for i in 0..8000 {
        let crest = if i % 20 == 0 { 12.0 } else { 0.0 };
        tick_clipped(&mut c, peak(i, -30.0) + crest);
    }
    let speech_dbfs = -30.0 + c.applied_db();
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
fn daemon_stays_inside_calibrated_window() {
    // A microphone weak enough to ask for 300%, and loud enough to ask for a deep
    // cut, still only moves between the two volumes its owner established by
    // speaking close and far. That window is the whole of the daemon's authority.
    let mut quiet = SourceController::new(1.0, -12.0, None).unwrap();
    quiet.set_window(0.8, 1.2);
    background(&mut quiet, -100.0);
    for i in 0..4000 {
        tick(&mut quiet, peak(i, -48.0));
    }
    assert!(
        quiet.applied_volume() <= 1.2,
        "climbed to {}",
        quiet.applied_volume()
    );
    assert!(
        quiet.applied_volume() > 1.0,
        "never climbed: {}",
        quiet.applied_volume()
    );

    let mut loud = SourceController::new(1.0, -12.0, None).unwrap();
    loud.set_window(0.8, 1.2);
    for _ in 0..2000 {
        tick(&mut loud, 5.0);
    }
    assert!(
        loud.applied_volume() >= 0.8,
        "fell to {}",
        loud.applied_volume()
    );
    assert!(
        loud.applied_volume() < 1.0,
        "never fell: {}",
        loud.applied_volume()
    );
}

#[test]
fn weak_mic_reaches_300_percent() {
    let mut c = SourceController::new(1.0, -12.0, Some(-50.0)).unwrap();
    background(&mut c, -105.0);
    for i in 0..4000 {
        tick(&mut c, peak(i, -48.0));
    }
    assert!((c.applied_volume() - 3.0).abs() < f32::EPSILON);
    assert!(c.policy.current_gain_db() <= MAX_VOL_DB + 1e-6);
}

#[test]
fn distant_source_raises_gain_slowly() {
    let mut c = SourceController::new(1.0, -12.0, Some(-50.0)).unwrap();
    background(&mut c, -100.0);
    for i in 0..2000 {
        tick(&mut c, peak(i, -35.0));
    }
    let before = c.applied_db();
    // 25 dB below the learned reference: half a minute of it must not chase the
    // room up, so a distant voice or a television cannot raise the gain under a
    // speaker who has merely paused.
    for i in 0..600 {
        tick(&mut c, peak(i, -60.0));
    }
    let drifted = c.applied_db() - before;
    assert!(
        (0.0..8.0).contains(&drifted),
        "drifted {drifted} dB in 30 s"
    );
    // The owner speaking again raises the reference at once, so their own voice
    // is back inside the comfort zone around the target rather than over it.
    for i in 0..2000 {
        tick(&mut c, peak(i, -35.0));
    }
    let output = -35.0 + c.applied_db();
    assert!((-16.6..=-7.4).contains(&output), "{output}");
}

#[test]
fn startup_never_jumps_volume() {
    for volume in [0.0, 0.1, 0.3, 1.0, 3.0] {
        let mut c = SourceController::new(volume, -12.0, Some(-50.0)).unwrap();
        for _ in 0..400 {
            let step = c.observe(-70.0, DT, false, true).unwrap();
            assert!(step.requested_volume.is_none());
        }
        assert_eq!(c.applied_volume(), volume);
    }
    let mut c = SourceController::new(1.0, -12.0, Some(-50.0)).unwrap();
    for i in 0..400 {
        let step = c.observe(peak(i, 10.0), DT, true, true).unwrap();
        assert_eq!(step.decision.state, "muted");
        assert!(step.requested_volume.is_none());
    }
}

#[test]
fn high_start_reduces_without_vad() {
    let mut c = SourceController::new(3.0, -12.0, Some(-50.0)).unwrap();
    let before = c.applied_db();
    for _ in 0..40 {
        tick(&mut c, 5.0);
    }
    assert!(before - c.applied_db() > 20.0);
    // Peak safety acted on its own. A level that loud, and that steady, is not
    // somebody speaking, so nothing here may authorize a boost either.
    assert_eq!(
        c.observe(5.0, DT, false, true)
            .unwrap()
            .features
            .speech_probability,
        0.0
    );
}

#[test]
fn manual_change_holds_and_resets() {
    let mut c = SourceController::new(1.0, -12.0, Some(-50.0)).unwrap();
    background(&mut c, -100.0);
    for i in 0..500 {
        tick(&mut c, peak(i, -40.0));
    }
    assert!(c.policy.current_gain_db() > 5.0);
    c.external_volume_change(0.7).unwrap();
    assert_eq!(c.policy.current_gain_db(), 0.0);
    assert_eq!(c.applied_volume(), 0.7);
    c.interrupt();
    for i in 0..(HAND_REST_S / DT) as usize - 1 {
        let step = c.observe(peak(i, 20.0), DT, false, true).unwrap();
        assert_eq!(step.decision.state, "manual_hold");
        assert!(step.requested_volume.is_none());
    }
}

#[test]
fn source_restart_has_independent_calibration() {
    let mut first = SourceController::new(1.0, -12.0, Some(-50.0)).unwrap();
    background(&mut first, -90.0);
    for i in 0..300 {
        tick(&mut first, peak(i, -30.0));
    }
    assert!(first.primary_dbfs().is_some());
    let second = SourceController::new(0.5, -12.0, Some(-50.0)).unwrap();
    assert!(second.primary_dbfs().is_none());
    assert_eq!(second.policy.current_gain_db(), 0.0);
}

#[test]
fn readback_fault_never_assumes_gain() {
    let mut c = SourceController::new(1.0, -12.0, Some(-50.0)).unwrap();
    c.actuator_fault();
    for i in 0..400 {
        let step = c.observe(peak(i, 30.0), DT, false, true).unwrap();
        assert_eq!(step.decision.state, "actuator_fault");
        assert!(step.requested_volume.is_none());
    }
    assert_eq!(c.applied_volume(), 1.0);
}

#[test]
fn coarse_readback_keeps_boosting() {
    let mut c = SourceController::new(1.0, -12.0, Some(-50.0)).unwrap();
    background(&mut c, -100.0);
    for i in 0..4000 {
        let step = c
            .observe(peak(i, -48.0) + c.applied_db(), DT, false, true)
            .unwrap();
        if let Some(requested) = step.requested_volume {
            let coarse = ((requested * 10.0).round() / 10.0).clamp(0.1, 3.0);
            c.acknowledge_volume(requested, coarse).unwrap();
        }
    }
    assert!((c.applied_volume() - 3.0).abs() < f32::EPSILON);
}

#[test]
fn maximum_request_sent_once() {
    let mut c = SourceController::new(1.0, -12.0, Some(-50.0)).unwrap();
    background(&mut c, -100.0);
    let mut late_requests = 0;
    for i in 0..4000 {
        let step = c
            .observe(peak(i, -48.0) + c.applied_db(), DT, false, true)
            .unwrap();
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
    let mut c = SourceController::new(1.0, -12.0, Some(-50.0)).unwrap();
    background(&mut c, -100.0);
    for i in 0..4000 {
        let step = c
            .observe(peak(i, -48.0) + c.applied_db(), DT, false, true)
            .unwrap();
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
        assert!(SourceController::new(bad, -12.0, Some(-50.0)).is_err());
    }
    assert!(!volume_changed(0.21, 0.21));
    assert!(volume_changed(0.22, 0.21));
}

#[test]
fn censored_quiet_start_never_jumps() {
    let mut c = SourceController::new(0.3, -12.0, Some(-50.0)).unwrap();
    background(&mut c, -95.0); // Measured noise < -120 dBFS at the initial volume.
    assert_eq!(c.applied_volume(), 0.3);
    for i in 0..4000 {
        // Natural word gaps expose the changing raw noise floor as gain rises.
        tick(&mut c, if i % 80 > 65 { -95.0 } else { peak(i, -32.0) });
    }
    assert!((-16.6..=-7.4).contains(&(-32.0 + c.applied_db())));
    assert!(c.applied_volume() > 1.5);
}

#[test]
fn hiss_vetoes_boost_only_when_heard() {
    // Measured on this project's own hardware: a webcam converter hisses at
    // -39 dBFS raw while the chain delivers digital silence. Judging the boost
    // on the raw floor blocks the level on every microphone with a noisy
    // converter, so the veto has to follow the noise somebody can hear.
    let speak = |c: &mut SourceController| {
        background(c, -60.0);
        for i in 0..4000 {
            tick(c, peak(i, -30.0));
        }
    };
    let mut vetoed = SourceController::new(1.0, -12.0, Some(-50.0)).unwrap();
    speak(&mut vetoed);
    let mut delivered_clean = SourceController::new(1.0, -12.0, None).unwrap();
    speak(&mut delivered_clean);
    // The ceiling sits 10 dB over the hiss.
    assert!(
        vetoed.applied_db() <= 10.0,
        "vetoed {}",
        vetoed.applied_db()
    );
    assert!(
        delivered_clean.applied_db() > 12.0,
        "clean {}",
        delivered_clean.applied_db()
    );
}

#[test]
fn rejected_speech_stops_boosting() {
    let mut c = SourceController::new(1.0, -12.0, None).unwrap();
    background(&mut c, -90.0);
    for i in 0..80 {
        tick(&mut c, peak(i, -40.0));
    }
    for _ in 0..30 {
        let step = c.observe(-60.0, DT, false, false).unwrap();
        assert_eq!(step.features.speech_probability, 0.0);
        assert!(step.requested_volume.is_none());
    }
}

#[test]
fn narrow_window_unwinds_gain() {
    let mut c = SourceController::new(1.0, -12.0, None).unwrap();
    assert!(c.set_window(0.8, 1.2));
    background(&mut c, -100.0);
    for i in 0..2000 {
        tick(&mut c, peak(i, -45.0));
    }
    assert!(c.policy.current_gain_db() <= wpctl_to_db(1.2) + 1e-6);
}

#[test]
fn opposite_direction_ack_is_foreign() {
    let mut c = SourceController::new(1.0, -12.0, None).unwrap();
    assert!(c.acknowledge_volume(1.1, 0.9).is_err());
    assert!(c.faulted);
}

#[test]
fn integer_percent_windows_survive_roundoff() {
    for percent in 1..=300 {
        let volume = percent as f32 / 100.0;
        let mut controller = SourceController::new(volume, -12.0, None).unwrap();
        assert!(
            controller.set_window(volume, volume),
            "{percent}% became empty"
        );
        assert_eq!(controller.window(), Some((volume, volume)));
    }
}

#[test]
fn external_low_change_stays_valid() {
    let mut controller = SourceController::new(1.5, -12.0, None).unwrap();
    assert!(controller.set_window(1.0, 2.0));
    assert!(controller.external_volume_change(0.5).unwrap());
    for _ in 0..100 {
        let step = controller.observe(0.0, 0.05, false, true).unwrap();
        assert!(step.requested_volume.is_none());
    }
}

/// Guards: regression: under load a write may land after its readback, and
/// the volume that comes then is the daemon's own.
#[test]
fn late_write_keeps_wheel() {
    let mut controller = SourceController::new(1.0, -12.0, None).unwrap();
    controller.acknowledge_volume(1.2, 1.0).unwrap();
    assert!(!controller.external_volume_change(1.2).unwrap());
    assert_eq!(controller.applied_volume(), 1.2);
    assert!(controller.external_volume_change(1.0).unwrap());
}

/// Settle on a voice at -30 dBFS at unity, inside a window that leaves room
/// to climb, then play `quieter` for `seconds`; the gain it added and the
/// gain in the end.
fn drift_under(quieter: f64, seconds: usize) -> (f64, f64) {
    let mut c = SourceController::new(1.0, -12.0, Some(-50.0)).unwrap();
    c.set_window(0.6, 2.5);
    background(&mut c, -80.0);
    for i in 0..1200 {
        tick(&mut c, peak(i, -30.0));
    }
    let before = c.applied_db();
    for i in 0..seconds * 20 {
        tick(&mut c, peak(i, quieter));
    }
    (c.applied_db() - before, c.applied_db())
}

/// Guards: regression: talk 12 dB under the person's voice, a conversation
/// behind them, raised the capture to the top of its window in seconds.
#[test]
fn background_talk_barely_moves() {
    let (soon, later) = (drift_under(-42.0, 5).0, drift_under(-42.0, 20).0);
    assert!(soon < 2.0, "{soon} dB in 5 s");
    assert!(later < 5.0, "{later} dB in 20 s");
}

/// The person's own voice 6 dB quieter for two minutes, as from farther
/// away, is followed back into the comfort zone around the target.
#[test]
fn farther_voice_followed_in_minutes() {
    let output = -36.0 + drift_under(-36.0, 120).1;
    assert!((-16.6..=-7.4).contains(&output), "{output}");
}

/// Guards: regression: the volume moves only while a voice is heard. A pass
/// lifting a weak microphone holds still through a pause, where the voice
/// gate leaves the meter at its floor, instead of walking on toward the
/// target.
/// Speech whose syllables are a frame long, with two frames of silence
/// between them, still brings the volume up: a gap between words keeps the
/// speech heard before it, and the volume moves only on the syllables.
#[test]
fn choppy_speech_moves_the_volume() {
    let mut c = SourceController::for_calibration(0.3, -18.0, Some(-50.0)).unwrap();
    background(&mut c, -95.0);
    let before = c.applied_db();
    for i in 0..600 {
        let syllable = i % 3 == 0;
        let at = c.applied_db();
        let step = tick(&mut c, if syllable { peak(i, -45.0) } else { -95.0 });
        if !syllable {
            assert_eq!(step.decision.state, "voice_pause");
            assert!(
                (c.applied_db() - at).abs() < 1e-9,
                "a pause moved the volume"
            );
        }
    }
    assert!(
        c.applied_db() - before > 6.0,
        "{before} -> {}",
        c.applied_db()
    );
}

#[test]
fn pauses_hold_the_volume() {
    let mut c = SourceController::for_calibration(0.3, -18.0, Some(-50.0)).unwrap();
    background(&mut c, -95.0);
    for i in 0..60 {
        tick(&mut c, peak(i, -45.0));
    }
    let before = c.applied_db();
    for _ in 0..60 {
        tick(&mut c, -95.0);
    }
    assert!(
        (c.applied_db() - before).abs() < 1e-9,
        "{before} -> {}",
        c.applied_db()
    );
}

/// Guards: regression: a pause while the volume still climbs toward a quiet
/// voice leaves the walk unfinished, so a pass waits for more voice instead of
/// settling short of it.
#[test]
fn walk_outlasts_pause() {
    let mut c = SourceController::for_calibration(0.3, -18.0, Some(-50.0)).unwrap();
    background(&mut c, -95.0);
    for i in 0..60 {
        tick(&mut c, peak(i, -45.0));
    }
    let pause = tick(&mut c, -95.0);
    assert!(pause.paused && pause.walking, "{}", pause.decision.state);
    let mut i = 60;
    while tick(&mut c, peak(i, -45.0)).walking {
        i += 1;
        assert!(i < 2000, "the walk never ended at {} dB", c.applied_db());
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
    let mut c = SourceController::for_calibration(1.0, -12.0, None).unwrap();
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
    let mut c = SourceController::for_calibration(1.0, target, None).unwrap();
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
            let before = c.applied_db();
            tick(&mut c, input);
            assert!(
                c.applied_db() <= before + 1e-9,
                "sentence {sentence} frame {i}: {before:.2} -> {:.2} dB",
                c.applied_db()
            );
        }
    }
    let loudest = -4.0 + c.applied_db();
    assert!(
        loudest <= bigsound_audio::ALMOST_TOO_LOUD_DBFS,
        "loudest frame at {loudest:.2} dBFS"
    );
}

/// A controller with no limits drawn, recording at `volume`.
fn recording(volume: f32) -> SourceController {
    let mut c = SourceController::new(volume, -9.0, None).unwrap();
    c.begin_capture();
    background(&mut c, -80.0);
    c
}

/// Guards: regression: a distant voice heard first raises the volume only as
/// far as the person's own voice then stays clear of distortion.
#[test]
fn distant_first_voice_bounded() {
    let mut c = recording(1.0);
    for i in 0..1000 {
        tick(&mut c, peak(i, -45.0));
    }
    assert!(c.applied_db() <= 12.1, "{}", c.applied_db());
    for i in 0..300 {
        tick(&mut c, peak(i, -15.0));
    }
    assert!((c.applied_db() - 6.0).abs() < 3.0, "{}", c.applied_db());
}

/// The bound of an unproven voice lifts for a weak microphone whose person
/// keeps speaking.
#[test]
fn weak_microphone_unbounded_once_proven() {
    let mut c = recording(1.0);
    for i in 0..3000 {
        tick(&mut c, peak(i, -34.0));
    }
    assert!((c.applied_db() - 25.0).abs() < 3.0, "{}", c.applied_db());
}

/// Guards: regression: what the noise filter leaves of an empty room moves no
/// volume, a level kept of the person or not.
#[test]
fn room_murmur_moves_nothing() {
    for kept in [None, Some(-20.0)] {
        let mut c = SourceController::new(1.0, -9.0, None).unwrap();
        if let Some(level) = kept {
            c.remember_voice(level);
        }
        c.begin_capture();
        background(&mut c, -100.0);
        for i in 0..2400 {
            tick(&mut c, peak(i, -62.0));
        }
        assert!(c.applied_db().abs() < 1e-9, "{kept:?}: {}", c.applied_db());
    }
}

/// A microphone found at 30% needs no proof of who speaks to come back to
/// 100%.
#[test]
fn low_microphone_rises_at_once() {
    let mut c = recording(0.3);
    for i in 0..400 {
        tick(&mut c, peak(i, -15.0));
    }
    assert!(c.applied_volume() > 0.95, "{}", c.applied_volume());
}

/// Guards: regression: a volume write that times out and lands late leaves
/// the automatic volume running.
#[test]
fn failed_write_recovers() {
    let mut c = recording(1.0);
    for i in 0..1200 {
        tick(&mut c, peak(i, -15.0));
    }
    c.actuator_fault();
    for i in 0..100 {
        let step = tick(&mut c, peak(i, -15.0));
        assert_eq!(step.requested_volume, None);
    }
    let heard = c.heard_voice().unwrap();
    c.recover(0.6).unwrap();
    assert!((c.heard_voice().unwrap() - heard).abs() < 1e-6);
    background(&mut c, -80.0);
    for i in 0..600 {
        tick(&mut c, peak(i, -15.0));
    }
    assert!((c.applied_db() - 6.0).abs() < 3.0, "{}", c.applied_db());
}

/// A volume set by hand, too low or too high for the voice, is leveled from
/// there within the same capture.
#[test]
fn hand_set_volume_levels_again() {
    // The voice needs 6 dB to reach the target.
    for volume in [0.5, 1.45] {
        let mut c = recording(1.0);
        for i in 0..1200 {
            tick(&mut c, peak(i, -15.0));
        }
        c.external_volume_change(volume).unwrap();
        for i in 0..1200 {
            tick(&mut c, peak(i, -15.0));
        }
        assert!(
            (c.applied_db() - 6.0).abs() < 3.0,
            "{volume}: {}",
            c.applied_db()
        );
    }
}

/// The microphone moved away and the person raised its volume: the voice kept
/// from before does not bring it back down.
#[test]
fn hand_raised_volume_follows_farther_voice() {
    let mut c = recording(1.0);
    for i in 0..1200 {
        tick(&mut c, peak(i, -15.0));
    }
    c.external_volume_change(1.5).unwrap();
    for i in 0..1200 {
        tick(&mut c, peak(i, -35.0));
    }
    assert!(c.applied_volume() > 1.5, "{}", c.applied_volume());
}

/// The microphone's own knob turned down 15 dB: once the quieter voice is
/// known to be the person's, the volume makes up for it, the bound of an
/// unproven voice included. Until then it stays.
#[test]
fn turned_down_microphone_made_up_for() {
    let mut c = recording(1.0);
    for i in 0..600 {
        tick(&mut c, peak(i, -15.0));
    }
    let before = c.applied_db();
    let mut speaker = None;
    for i in 0..400 {
        speaker = tick(&mut c, peak(i, -30.0)).speaker.or(speaker);
    }
    assert_eq!(speaker, Some(Speaker::Quieter));
    assert!((c.applied_db() - before).abs() < 1.0, "{}", c.applied_db());
    c.person_is_quieter();
    for i in 0..600 {
        tick(&mut c, peak(i, -30.0));
    }
    assert!((c.applied_db() - 21.0).abs() < 3.0, "{}", c.applied_db());
}

/// The level heard at one volume is the same voice at another: what the next
/// capture starts from.
#[test]
fn voice_kept_whatever_the_volume() {
    let mut c = recording(0.6);
    for i in 0..600 {
        tick(&mut c, peak(i, -15.0));
    }
    let heard = c.heard_voice().unwrap();
    assert!((heard + 15.0).abs() < 3.0, "{heard}");
    let mut next = recording(1.5);
    next.remember_voice(heard);
    let start = next.applied_db();
    for i in 0..500 {
        tick(&mut next, peak(i, -40.0));
    }
    assert!(next.applied_db() <= start + 0.5, "{}", next.applied_db());
    assert_eq!(next.heard_voice(), None, "only a distant voice spoke");
}

/// Even out brings the voice to its loudness before PipeWire's part of the
/// volume: a soft voice raises nothing past 100%, and a volume left above
/// comes back at once, with nobody speaking.
#[test]
fn volume_never_undoes_even_out() {
    for (software_only, started, expected) in
        [(false, 1.5, 1.0), (true, 0.6, 1.0), (true, 1.5, 1.0)]
    {
        let mut c = SourceController::new(started, -9.0, None).unwrap();
        c.follow_even_out(true, software_only);
        for peak in [-90.0, -1.0] {
            let step = c.observe(peak, 0.05, false, true).unwrap();
            assert_eq!(step.requested_volume, Some(expected), "{started} {peak}");
        }
    }
    let mut c = SourceController::new(1.0, -9.0, None).unwrap();
    c.follow_even_out(true, false);
    c.begin_capture();
    for i in 0..1200 {
        let voice = -40.0 + [-6.0, -3.0, 0.0, -3.0][(i / 3) % 4];
        let step = c.observe(voice, 0.05, false, true).unwrap();
        assert_eq!(step.requested_volume.filter(|&v| v > 1.0), None);
    }
}

/// Limits drawn above 100% give way to Even out instead of faulting, drawn
/// before it runs or while it does.
#[test]
fn drawn_limits_yield_to_even_out() {
    for (volume, before) in [(1.3, (1.2, 1.5)), (0.8, (0.6, 0.9))] {
        let mut c = SourceController::new(volume, -9.0, None).unwrap();
        c.set_window(before.0, before.1);
        c.follow_even_out(true, false);
        c.set_window(1.2, 1.5);
        let step = c.observe(-90.0, 0.05, false, true).unwrap();
        assert_eq!(step.requested_volume, Some(1.0), "from {volume}");
        c.acknowledge_volume(1.0, 1.0).unwrap();
    }
}
