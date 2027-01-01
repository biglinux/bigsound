use super::*;

const DT: f64 = 0.05;

/// A microphone a person speaks into, whose mixer moves in steps of `step_db`
/// up to `most_hardware_db`; `step_db` 0 is a mixer that takes any volume.
struct Microphone {
    level: InputLevel,
    step_db: f64,
    most_hardware_db: f64,
    placement: Placement,
    /// Every volume written, with when.
    writes: Vec<(f64, f32)>,
    clock_s: f64,
}

/// The peak of frame `i` of a word against its loudest.
fn word(i: usize) -> f64 {
    [-6.0, -3.0, 0.0, -3.0, -18.0][(i / 3) % 5]
}

const RIDE: Placement = Placement {
    ridden: true,
    mixed: false,
    software_only: false,
};

const SOFTWARE: Placement = Placement {
    software_only: true,
    ..RIDE
};

impl Microphone {
    fn new(volume: f32, placement: Placement) -> Self {
        Self::stepped(volume, placement, 0.0, f64::INFINITY)
    }

    fn stepped(volume: f32, placement: Placement, step_db: f64, most_hardware_db: f64) -> Self {
        let mut microphone = Self {
            level: InputLevel::new(volume, 0.0).unwrap(),
            step_db,
            most_hardware_db,
            placement,
            writes: Vec::new(),
            clock_s: 0.0,
        };
        microphone.level.place(placement);
        let software_db = microphone.software_db(volume);
        microphone.level.settle(volume, software_db);
        microphone.level.begin_recording();
        microphone
    }

    /// PipeWire's part of `volume`: ALSA takes the mixer's step under it.
    fn software_db(&self, volume: f32) -> f64 {
        let volume_db = wpctl_to_db(volume);
        if self.placement.software_only {
            return volume_db;
        }
        let hardware_db = if self.step_db > 0.0 {
            (volume_db / self.step_db + 1e-6).floor() * self.step_db
        } else {
            volume_db
        };
        volume_db - hardware_db.min(self.most_hardware_db)
    }

    /// `seconds` of words whose loudest syllables peak at `at_unity` with the
    /// volume at 100%.
    fn hear(&mut self, at_unity: f64, seconds: f64) {
        self.hear_shaped(seconds, |i| at_unity + word(i));
    }

    fn silence(&mut self, seconds: f64) {
        self.hear_shaped(seconds, |_| -130.0);
    }

    fn hear_shaped(&mut self, seconds: f64, at_unity: impl Fn(usize) -> f64) {
        for i in 0..(seconds / DT).round() as usize {
            self.clock_s += DT;
            let software_db = self.level.software_db;
            let hardware_db = self.level.volume_db() - software_db;
            // The converter reports nothing past full scale.
            let converted = if self.placement.software_only {
                at_unity(i).min(0.0)
            } else {
                (at_unity(i) + hardware_db).min(0.0)
            };
            let heard = self.level.hear(converted + software_db, DT, false);
            if let Some(volume) = heard.request {
                self.level.asked(volume);
                let software_db = self.software_db(volume);
                self.level.written(volume, software_db).unwrap();
                self.writes.push((self.clock_s, volume));
            }
        }
    }

    fn volume(&self) -> f32 {
        self.level.volume()
    }

    fn hardware_db(&self) -> f64 {
        self.level.hardware_db()
    }

    /// Set the volume by hand.
    fn turn(&mut self, volume: f32) {
        let software_db = self.software_db(volume);
        self.level.moved(volume, software_db).unwrap();
    }
}

/// A voice the microphone takes well is left alone, whichever its loudness:
/// the ride evens it out.
#[test]
fn voice_in_range_moves_nothing() {
    for at_unity in [-27.0, -15.0, -5.0] {
        let mut microphone = Microphone::new(1.0, RIDE);
        microphone.hear(at_unity, 60.0);
        assert_eq!(microphone.writes, [], "at {at_unity} dBFS");
    }
}

/// A voice that overloads the converter is lowered as soon as it is known for
/// speech, and never raised back in that recording.
#[test]
fn overload_lowered_at_once() {
    let mut microphone = Microphone::new(1.0, RIDE);
    microphone.hear(6.0, 5.0);
    let (at, _) = microphone.writes[0];
    assert!(at < 3.0, "{at} s");
    let peak = 6.0 + microphone.hardware_db();
    assert!((-10.0..HOT_DBFS).contains(&peak), "{peak} dBFS");
    let lowered = microphone.volume();
    microphone.hear(6.0, 60.0);
    microphone.hear(-45.0, 70.0);
    assert!(microphone.volume() <= lowered, "{}", microphone.volume());
    microphone.level.begin_recording();
    microphone.hear(-45.0, 70.0);
    assert_eq!(microphone.volume(), 1.0, "the next recording");
}

/// What PipeWire amplifies past the converter is no overload of it: the volume
/// comes down in steps.
#[test]
fn amplified_voice_overloads_nothing() {
    let mut microphone = Microphone::stepped(1.5, Placement::default(), 0.0, 0.0);
    microphone.hear(-12.0, 30.0);
    let step = wpctl_to_db(1.5) - wpctl_to_db(microphone.writes[0].1);
    assert!((0.0..3.3).contains(&step), "{step} dB");
}

/// One clap or knock is no voice that overloads.
#[test]
fn single_knock_lowers_nothing() {
    let mut microphone = Microphone::new(1.0, RIDE);
    microphone.hear_shaped(60.0, |i| if i % 200 == 198 { 0.0 } else { -20.0 + word(i) });
    assert_eq!(microphone.writes, []);
}

/// A graph that mixes two channels down halves a voice that arrives in one,
/// so its peaks tell an overload 6 dB sooner.
#[test]
fn one_channel_overload_seen_through_mixdown() {
    let mixed = Placement {
        mixed: true,
        ..RIDE
    };
    let mut microphone = Microphone::new(1.0, mixed);
    microphone.hear(-6.0, 5.0);
    assert!(microphone.volume() < 1.0);
    let mut microphone = Microphone::new(1.0, RIDE);
    microphone.hear(-6.0, 5.0);
    assert_eq!(microphone.volume(), 1.0);
}

/// A voice too faint for the converter is raised at most 3 dB at a time, up to
/// the aim or the microphone's whole volume.
#[test]
fn faint_voice_raised_in_steps() {
    let mut microphone = Microphone::new(0.5, RIDE);
    microphone.hear(-13.0, 60.0);
    let peak = -13.0 + microphone.hardware_db();
    assert!((-17.0..=-13.0).contains(&peak), "{peak} dBFS");
    let mut before = 0.5;
    for &(at, volume) in &microphone.writes {
        let step = wpctl_to_db(volume) - wpctl_to_db(before);
        assert!((0.0..3.3).contains(&step), "{step} dB at {at} s");
        before = volume;
    }
    let mut weak = Microphone::new(0.5, RIDE);
    weak.hear(-50.0, 60.0);
    assert_eq!(weak.volume(), 1.0, "the ride does the rest");
}

/// Guards: regression: a television 25 dB under the person raised the volume
/// while they listened.
#[test]
fn distant_voice_between_sentences_raises_nothing() {
    let mut microphone = Microphone::new(1.0, RIDE);
    let mut alone = Microphone::new(1.0, Placement::default());
    for microphone in [&mut microphone, &mut alone] {
        for _ in 0..5 {
            microphone.hear(-9.0, 6.0);
            microphone.hear(-34.0, 20.0);
        }
        assert_eq!(microphone.writes, []);
    }
}

/// A recording starts from half the volume or more, before anyone speaks, or
/// from less where that was measured to fit the voice, also once a person turns
/// it down further.
#[test]
fn recording_starts_audible() {
    for (volume, measured, expected) in [
        (0.2, 0.0, 0.5),
        (0.2, 0.35, 0.35),
        (0.7, 0.35, 0.7),
        (0.2, 0.9, 0.5),
    ] {
        let mut microphone = Microphone::new(volume, RIDE);
        microphone.level.measured(measured);
        microphone.silence(1.0);
        assert_eq!(microphone.volume(), expected, "{volume} {measured}");
    }
    let mut turned = Microphone::new(0.35, RIDE);
    turned.level.measured(0.35);
    for (by_hand, expected) in [(0.25, 0.35), (0.4, 0.5), (0.25, 0.5)] {
        turned.turn(by_hand);
        turned.level.begin_recording();
        turned.silence(1.0);
        assert_eq!(turned.volume(), expected, "{by_hand} by hand");
    }
}

/// Guards: regression: each recording of a hot microphone began at 50%,
/// clipped, until the voice was cut again.
#[test]
fn cut_volume_kept_between_recordings() {
    let mut microphone = Microphone::new(0.5, RIDE);
    microphone.level.measured(0.45);
    microphone.hear(20.0, 20.0);
    let cut = microphone.volume();
    assert!(cut < 0.45, "{cut}");
    microphone.writes.clear();
    microphone.level.begin_recording();
    microphone.hear(20.0, 20.0);
    assert_eq!(microphone.writes, []);
    // The settings are read again with the pass saved before the cut.
    microphone.level.measured(0.45);
    microphone.level.begin_recording();
    microphone.hear(20.0, 20.0);
    assert_eq!(microphone.writes, []);
}

/// Guards: regression: a mixer with coarse steps moved up and down across the
/// aim for as long as the recording lasted.
#[test]
fn volume_settles_on_any_mixer() {
    for step_db in [0.0, 1.5, 3.0, 6.0, 10.0, 20.0] {
        for at_unity in (-40..=6).step_by(2) {
            for started in [0.3, 1.0] {
                for placement in [RIDE, Placement::default()] {
                    let mut microphone = Microphone::stepped(started, placement, step_db, 0.0);
                    // Past the minute of speech that tells its level.
                    microphone.hear(f64::from(at_unity), 90.0);
                    microphone.writes.clear();
                    microphone.hear(f64::from(at_unity), 60.0);
                    assert_eq!(
                        microphone.writes,
                        [],
                        "steps of {step_db} dB, {at_unity} dBFS from {started}, {placement:?}"
                    );
                }
            }
        }
    }
}

/// Muted or at 0% the microphone stays as the person left it.
#[test]
fn silenced_microphone_stays_silent() {
    for (volume, muted) in [(0.0, false), (0.2, true)] {
        let mut level = InputLevel::new(volume, 0.0).unwrap();
        level.place(RIDE);
        level.begin_recording();
        for i in 0..400 {
            let heard = level.hear(-10.0 - f64::from(i % 3) * 3.0, DT, muted);
            assert_eq!((heard.request, heard.person), (None, false));
        }
    }
}

/// A microphone whose whole volume PipeWire applies after the ride plays at
/// 100%, once a hand on the slider has rested.
#[test]
fn software_volume_stays_whole() {
    for started in [0.4, 1.5] {
        let mut microphone = Microphone::new(started, SOFTWARE);
        microphone.silence(0.1);
        assert_eq!(microphone.volume(), 1.0, "from {started}");
        microphone.hear(3.0, 20.0);
        assert_eq!(microphone.volume(), 1.0, "it lowers no overload");
        microphone.turn(0.6);
        microphone.silence(2.0);
        assert_eq!(microphone.volume(), 0.6);
        microphone.silence(2.0);
        assert_eq!(microphone.volume(), 1.0);
    }
}

/// PipeWire's part of the volume, which would undo the ride, is taken off
/// without moving the mixer.
#[test]
fn software_remainder_trimmed() {
    let mut microphone = Microphone::stepped(0.75, RIDE, 3.0, 0.0);
    let hardware_db = microphone.hardware_db();
    assert!(microphone.level.software_db > MOST_SOFTWARE_DB);
    microphone.silence(5.0);
    assert!(microphone.level.software_db <= MOST_SOFTWARE_DB);
    assert_eq!(microphone.hardware_db(), hardware_db);
    assert_eq!(microphone.writes.len(), 1);
}

/// A mixer with steps past one raise is still climbed; one that has no step
/// left goes back to where it was, and is not asked again.
#[test]
fn coarse_mixer_climbed_or_restored() {
    let mut climbed = Microphone::stepped(db_to_wpctl(-20.0), RIDE, 10.0, 0.0);
    climbed.level.starting = false;
    climbed.hear(-35.0, 60.0);
    assert_eq!(climbed.hardware_db().round(), 0.0);

    let mut stuck = Microphone::stepped(0.5, RIDE, 1.0, -20.0);
    let hardware_db = stuck.hardware_db();
    stuck.hear(-40.0, 60.0);
    assert_eq!(stuck.hardware_db(), hardware_db);
    let most = stuck.writes.iter().map(|(_, volume)| *volume);
    let most_db = wpctl_to_db(most.fold(0.0, f32::max));
    assert!(most_db < -20.0 + 13.0, "given up at {most_db} dB");
    let written = stuck.writes.len();
    stuck.hear(-40.0, 60.0);
    assert_eq!(stuck.writes.len(), written, "{:?}", stuck.writes);
}

/// A volume set by hand stands for the recording, save for an overload.
#[test]
fn hand_set_volume_stands() {
    let mut microphone = Microphone::new(1.0, RIDE);
    microphone.hear(-20.0, 5.0);
    microphone.turn(0.4);
    microphone.hear(-20.0, 60.0);
    assert_eq!(microphone.volume(), 0.4);
    microphone.turn(1.0);
    microphone.hear(6.0, 10.0);
    assert!(microphone.volume() < 1.0);
    microphone.turn(0.3);
    microphone.level.begin_recording();
    microphone.silence(1.0);
    assert_eq!(microphone.volume(), 0.5, "the next recording");
}

/// Guards: regression: past a volume set by hand, the sound still on its way
/// through the filters when an overload was lowered lowered it again.
#[test]
fn overload_past_a_hand_lowered_once() {
    let mut microphone = Microphone::new(0.4, RIDE);
    microphone.hear(-20.0, 5.0);
    microphone.turn(1.0);
    let mut writes = Vec::new();
    for i in 0..40 {
        // The meter still hears the sound taken before the write.
        if let Some(volume) = microphone.level.hear(word(i), DT, false).request {
            microphone.level.asked(volume);
            microphone.level.written(volume, 0.0).unwrap();
            writes.push(i as f64 * DT);
        }
    }
    assert!(writes.len() > 1, "{writes:?}");
    assert!(
        writes.windows(2).all(|pair| pair[1] - pair[0] >= REST_S),
        "{writes:?}"
    );
}

/// Drawn limits bind, up to 100% with the ride, and a new range binds a volume
/// set by hand.
#[test]
fn drawn_limits_bind() {
    for (placement, limits, started, expected) in [
        (RIDE, (0.6, 0.8), 1.0, 0.8),
        (RIDE, (0.6, 0.8), 0.3, 0.6),
        (RIDE, (1.2, 1.5), 0.7, 1.0),
        (Placement::default(), (1.2, 1.5), 0.7, 1.2),
        (SOFTWARE, (0.6, 0.8), 0.7, 1.0),
    ] {
        let mut microphone = Microphone::new(started, placement);
        microphone.turn(started);
        assert!(microphone.level.set_limits(limits.0, limits.1));
        microphone.silence(1.0);
        assert_eq!(microphone.volume(), expected, "{limits:?} from {started}");
        microphone.hear(-60.0, 30.0);
        microphone.hear(6.0, 30.0);
        let (low, high) = microphone.level.bounds();
        assert!((low..=high).contains(&microphone.volume()));
    }
    for widened in [None, Some((0.2, 1.0))] {
        let mut faint = Microphone::new(0.5, RIDE);
        assert!(faint.level.set_limits(0.2, 0.6));
        faint.hear(-40.0, 30.0);
        assert_eq!(faint.volume(), 0.6);
        match widened {
            Some((low, high)) => assert!(faint.level.set_limits(low, high)),
            None => faint.level.clear_limits(),
        }
        faint.hear(-40.0, 30.0);
        assert_eq!(faint.volume(), 1.0, "raised on with {widened:?}");
    }
    let mut cut_short = Microphone::new(0.5, RIDE);
    assert!(cut_short.level.set_limits(0.2, 0.8));
    cut_short.hear(-13.0, 30.0);
    assert_eq!(cut_short.volume(), 0.8);
    cut_short.level.clear_limits();
    cut_short.hear(-13.0, 30.0);
    assert!(
        cut_short.volume() > 0.9,
        "a raise the limits cut short goes on"
    );
    let mut freed = Microphone::new(0.7, RIDE);
    assert!(freed.level.set_limits(0.6, 0.8));
    freed.turn(0.3);
    freed.level.clear_limits();
    freed.silence(5.0);
    assert_eq!(freed.volume(), 0.3, "still as set by hand");
    let mut level = InputLevel::new(1.0, 0.0).unwrap();
    for (low, high) in [(0.8, 0.6), (f32::NAN, 1.0), (0.0, 0.004), (0.5, 4.0)] {
        assert!(!level.set_limits(low, high), "{low} {high}");
    }
}

/// With no voice graph the volume alone brings the voice to the meter's Good
/// zone, past 100% where the microphone is weak.
#[test]
fn volume_alone_reaches_good_zone() {
    for at_unity in [-30.0, 4.0] {
        let mut microphone = Microphone::new(1.0, Placement::default());
        microphone.hear(at_unity, 120.0);
        let peak = at_unity + microphone.level.volume_db();
        assert!((-13.0..=-6.0).contains(&peak), "{peak} dBFS");
    }
}

/// Guards: regression: under load a write may land after its readback, and the
/// volume that comes then is no hand on the slider.
#[test]
fn late_write_is_no_hand() {
    let mut level = InputLevel::new(1.0, 0.0).unwrap();
    level.place(RIDE);
    level.asked(0.8);
    level.written(1.0, 0.0).unwrap();
    level.moved(0.8, 0.0).unwrap();
    assert!(!level.by_hand);
    level.moved(0.9, 0.0).unwrap();
    assert!(level.by_hand);
}

/// A volume we asked for is no excuse once a channel moved: a person did it,
/// and the voice is heard anew.
#[test]
fn moved_channel_is_by_hand() {
    let mut microphone = Microphone::new(1.0, RIDE);
    microphone.hear(-15.0, 20.0);
    assert!(microphone.level.heard_voice());
    microphone.level.asked(1.0);
    microphone.level.rebalanced(1.0, 0.0).unwrap();
    assert!(microphone.level.by_hand);
    assert!(!microphone.level.heard_voice());
}

/// The volume a failed write left is unknown, so none is asked for until it
/// is read again.
#[test]
fn failed_write_asks_for_nothing() {
    let mut microphone = Microphone::new(1.0, RIDE);
    microphone.level.fault();
    microphone.hear(6.0, 10.0);
    assert_eq!(microphone.writes, []);
    microphone.level.recover(1.0, 0.0).unwrap();
    microphone.hear(6.0, 10.0);
    assert!(microphone.volume() < 1.0);
}

/// Limits above a volume set by hand never raise it because the voice
/// overloads the microphone.
#[test]
fn overload_under_the_limits_raises_nothing() {
    let mut microphone = Microphone::new(0.7, RIDE);
    assert!(microphone.level.set_limits(0.6, 0.8));
    microphone.turn(0.4);
    microphone.hear(26.0, 10.0);
    assert_eq!(microphone.writes, []);
}
