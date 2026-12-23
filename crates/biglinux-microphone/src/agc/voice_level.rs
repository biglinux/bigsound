//! The speaking level the daemon keeps for the person using a microphone.
//!
//! No one is asked to calibrate, so the level is learned from what the
//! microphone hears, and from one fact about a room: the person at the
//! computer is nearer the microphone than anybody else, so the loudest voice
//! that lasts is theirs. A voice well under it is somebody else's and raises
//! nothing. That judgment can be wrong, as when the person leans back, so a
//! quieter voice heard alone for long enough takes part of the level with it.

/// How far under the learned level a voice may be and still be the person's.
/// Near the 7 dB at which WebRTC's `SpeechLevelEstimatorExperimentalImpl`
/// tells a background speaker.
const SAME_VOICE_DB: f64 = 7.0;
/// A sound this far under the learned level is nobody's voice, however much it
/// moves like one: a filtered room still murmurs.
const NO_VOICE_DB: f64 = 35.0;
/// Speech near the level before it is taken for the person's.
const CONFIRM_S: f64 = 2.0;
/// Speech this long under a level nobody confirmed replaces it: the level was
/// a cough or a knock.
const MISTAKEN_S: f64 = 2.0;
/// And before the level may raise the volume without the bound of a capture's
/// start: whoever speaks first may not be the person.
const PROVEN_S: f64 = 60.0;
/// The level follows a louder voice slowly: the frame's own envelope already
/// lowers the volume for it.
const RISE_TAU_S: f64 = 5.0;
/// A voice more than [`SAME_VOICE_DB`] over the level is a shout or a laugh,
/// which leaves the level alone, until it lasted this long.
const LOUDER_S: f64 = 10.0;
/// And a softer one, within [`SAME_VOICE_DB`], over half a minute of speech.
const FALL_TAU_S: f64 = 30.0;
/// The level comes down by this much at most under where the person was last
/// heard: what a voice beside them can gain. Never under the loudest they were
/// in a capture, or a shout would leave their own voice short of the target.
const MAX_FALL_DB: f64 = 6.0;

/// When and how fast a voice under [`SAME_VOICE_DB`] takes the level down.
/// The farther under, the less likely it is the person's, and the longer it
/// has to be heard alone.
struct Release {
    after_s_per_db: f64,
    db_per_s: f64,
}

/// The person was heard in this capture: the quieter voice may well be
/// somebody else's.
const AFTER_CONFIRMED: Release = Release {
    after_s_per_db: 3.0,
    db_per_s: 1.0,
};
/// The level comes from an earlier capture and nobody has spoken near it:
/// the person may sit elsewhere, or the filters may have changed.
const AFTER_REMEMBERED: Release = Release {
    after_s_per_db: 1.5,
    db_per_s: 3.0,
};

/// Whose speech a frame is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Speaker {
    Person,
    /// Somebody far under the person's level: a colleague, or the person on a
    /// microphone turned down.
    Quieter,
}

/// Levels are in the caller's dB frame, which [`Self::rebase`] moves.
#[derive(Default)]
pub(super) struct VoiceLevel {
    level: Option<f64>,
    /// The level comes from a voice confirmed before.
    remembered: bool,
    /// The level where the person was last heard in this capture.
    confirmed: Option<f64>,
    /// Speech heard near the level, up to [`PROVEN_S`].
    near_s: f64,
    /// Speech heard far under it since the last near it.
    quiet_s: f64,
    /// Speech heard far over it since the last that was not.
    loud_s: f64,
}

impl VoiceLevel {
    /// A new capture, or other filters before the meter: the level kept is
    /// where to start from, not what was heard here.
    pub(super) fn distrust(&mut self) {
        self.remembered |= self.confirmed.is_some();
        self.confirmed = None;
        self.near_s = 0.0;
        self.quiet_s = 0.0;
        self.loud_s = 0.0;
    }

    /// Start from a level kept from an earlier capture.
    pub(super) fn remember(&mut self, level: f64) {
        self.level = Some(level);
        self.distrust();
        self.remembered = true;
    }

    /// Whether nobody's voice is known yet, so nothing says how far the
    /// volume is from it.
    pub(super) fn unknown(&self) -> bool {
        !self.remembered && self.confirmed.is_none()
    }

    /// The level, once the person was heard in this capture.
    pub(super) fn confirmed(&self) -> Option<f64> {
        self.confirmed.and(self.level)
    }

    /// Whether speech near the level lasted long enough to be the person's.
    pub(super) fn proven(&self) -> bool {
        self.near_s >= PROVEN_S
    }

    pub(super) fn rebase(&mut self, delta_db: f64) {
        self.level = self.level.map(|level| level + delta_db);
        self.confirmed = self.confirmed.map(|level| level + delta_db);
    }

    /// Whether `sound` is too far under the voice known to be anybody's.
    pub(super) fn murmur(&self, sound: f64) -> bool {
        !self.unknown() && self.level.is_some_and(|level| sound < level - NO_VOICE_DB)
    }

    /// The louder of the envelope and the level: a raised voice lowers the
    /// volume at once, a voice under the level leaves it alone.
    pub(super) fn reported(&self, envelope: f64) -> f64 {
        self.level.map_or(envelope, |level| envelope.max(level))
    }

    /// Fold in `dt` seconds of speech whose envelope is `envelope`; whose it
    /// is, once a voice is known.
    pub(super) fn hear(&mut self, envelope: f64, dt: f64) -> Option<Speaker> {
        if self.murmur(envelope) {
            return None;
        }
        // The first syllable starts faint: the loudest speech so far is the
        // guess until one lasts.
        let guessed_low = self.unknown() && self.level.is_none_or(|level| envelope > level);
        let mistaken = self.unknown() && self.quiet_s >= MISTAKEN_S;
        if guessed_low || mistaken {
            if self
                .level
                .is_some_and(|level| envelope > level + SAME_VOICE_DB)
                || mistaken
            {
                self.near_s = 0.0;
            }
            self.quiet_s = 0.0;
            self.level = Some(envelope);
        }
        let level = *self.level.get_or_insert(envelope);
        if envelope > level + SAME_VOICE_DB {
            self.quiet_s = 0.0;
            self.loud_s += dt;
            if self.loud_s >= LOUDER_S {
                self.loud_s = 0.0;
                self.near_s = 0.0;
                self.level = Some(envelope);
            }
            return self.confirmed.map(|_| Speaker::Person);
        }
        self.loud_s = 0.0;
        let near = envelope >= level - SAME_VOICE_DB;
        let next = if near {
            self.near_s = (self.near_s + dt).min(PROVEN_S);
            self.quiet_s = 0.0;
            let tau = if envelope > level {
                RISE_TAU_S
            } else {
                FALL_TAU_S
            };
            level + (envelope - level) * (1.0 - (-dt / tau).exp())
        } else {
            self.quiet_s += dt;
            let release = if self.confirmed.is_some() {
                AFTER_CONFIRMED
            } else {
                AFTER_REMEMBERED
            };
            if self.quiet_s <= release.after_s_per_db * (level - envelope) {
                return self.quieter();
            }
            level - release.db_per_s * dt
        };
        let floor = self
            .confirmed
            .map_or(f64::NEG_INFINITY, |heard| heard - MAX_FALL_DB);
        let next = next.max(floor);
        self.level = Some(next);
        if near && self.near_s >= CONFIRM_S {
            self.confirmed = Some(next);
        }
        if near {
            self.confirmed.map(|_| Speaker::Person)
        } else {
            self.quieter()
        }
    }

    fn quieter(&self) -> Option<Speaker> {
        (!self.unknown()).then_some(Speaker::Quieter)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f64 = 0.05;

    fn speak(level: &mut VoiceLevel, envelope: f64, seconds: f64) {
        for _ in 0..(seconds / DT).round() as usize {
            level.hear(envelope, DT);
        }
    }

    /// The person at -20 dB for 15 s.
    fn learned() -> VoiceLevel {
        let mut level = VoiceLevel::default();
        speak(&mut level, -20.0, 15.0);
        level
    }

    /// What each journey may add to the volume, against the person's own
    /// level: the design's promises, not the constants' arithmetic.
    #[test]
    fn other_voices_raise_little() {
        for (quieter_db, seconds, at_most) in [
            (20.0, 25.0, 0.0),
            (10.0, 25.0, 0.0),
            (20.0, 3600.0, MAX_FALL_DB),
            (5.0, 3600.0, 5.0),
            (6.9, 3600.0, 6.9),
        ] {
            let mut level = learned();
            speak(&mut level, -20.0 - quieter_db, seconds);
            let raised = -20.0 - level.reported(-90.0);
            assert!(
                raised <= at_most + 1e-9,
                "{quieter_db} dB under for {seconds} s raised {raised:.1} dB"
            );
        }
    }

    /// Only a voice at the person's level, heard long enough, is theirs.
    #[test]
    fn person_told_from_others() {
        let mut level = VoiceLevel::default();
        assert_eq!(level.hear(-20.0, DT), None, "one frame proves nobody");
        speak(&mut level, -20.0, 15.0);
        assert_eq!(level.hear(-20.0, DT), Some(Speaker::Person));
        assert_eq!(level.hear(-30.0, DT), Some(Speaker::Quieter));
    }

    /// Speech opens on a faint syllable: the level is the voice's, not that
    /// syllable's, as soon as it is confirmed.
    #[test]
    fn first_syllable_sets_no_level() {
        let mut level = VoiceLevel::default();
        level.hear(-42.0, DT);
        speak(&mut level, -19.0, 1.0);
        assert!(level.unknown(), "one second confirms nobody");
        speak(&mut level, -19.0, 1.5);
        assert!(!level.unknown());
        assert!((level.reported(-90.0) + 19.0).abs() < 0.5);
    }

    #[test]
    fn knock_before_voice_forgotten() {
        let mut level = VoiceLevel::default();
        speak(&mut level, -2.0, 0.3);
        speak(&mut level, -25.0, 5.0);
        assert!((level.reported(-90.0) + 25.0).abs() < 0.5);
        assert!(level.confirmed().is_some());
    }

    #[test]
    fn person_back_restores_level() {
        let mut level = learned();
        speak(&mut level, -40.0, 3600.0);
        speak(&mut level, -20.0, 15.0);
        assert!((level.reported(-90.0) + 20.0).abs() < 0.5);
    }

    #[test]
    fn laugh_leaves_person_near() {
        let mut level = learned();
        speak(&mut level, -8.0, 2.0);
        speak(&mut level, -20.0, 1.0);
        assert!(level.quiet_s == 0.0, "the person fell out of their level");
        speak(&mut level, -20.0, 60.0);
        assert!(level.reported(-90.0) < -17.0);
    }

    /// Guards: regression: a shout set the level, and 6 dB under it was the
    /// least the person's own voice counted for until the recording ended.
    #[test]
    fn shout_leaves_the_level() {
        let mut level = learned();
        speak(&mut level, -5.0, 5.0);
        assert!((level.reported(-90.0) + 20.0).abs() < 0.5);
        speak(&mut level, -5.0, 10.0);
        assert!((level.reported(-90.0) + 5.0).abs() < 0.5, "a nearer voice");
    }

    /// The person leans back 12 dB and stays there.
    #[test]
    fn farther_person_followed_whole() {
        let mut level = learned();
        speak(&mut level, -32.0, 120.0);
        assert!(level.reported(-90.0) < -31.0);
    }

    /// Somebody else speaks first on a microphone never used: the person
    /// takes the level over as they speak.
    #[test]
    fn louder_person_takes_over() {
        let mut level = VoiceLevel::default();
        speak(&mut level, -40.0, 30.0);
        speak(&mut level, -20.0, 15.0);
        speak(&mut level, -40.0, 25.0);
        assert!(level.reported(-90.0) > -22.0);
    }

    #[test]
    fn remembered_level_guards_new_capture() {
        let mut level = VoiceLevel::default();
        level.remember(-20.0);
        speak(&mut level, -40.0, 25.0);
        assert!((level.reported(-90.0) + 20.0).abs() < 1e-9);
        assert_eq!(level.confirmed(), None, "nobody was heard near it");
    }

    /// The person sits 18 dB farther than the level kept: they are heard
    /// within the first minutes, not left faint for the whole call.
    #[test]
    fn stale_memory_gives_way() {
        let mut level = VoiceLevel::default();
        level.remember(-20.0);
        speak(&mut level, -38.0, 90.0);
        assert!(level.reported(-90.0) < -30.0);
        assert!(level.confirmed().is_some());
    }

    /// An hour of a filtered room's murmur neither raises the volume nor
    /// passes for a voice.
    #[test]
    fn murmur_is_nobody() {
        let mut level = learned();
        speak(&mut level, -75.0, 3600.0);
        assert!((level.reported(-90.0) + 20.0).abs() < 0.5);
        assert_eq!(level.hear(-75.0, DT), None);
    }

    #[test]
    fn rebase_moves_every_level() {
        let mut level = learned();
        level.rebase(6.0);
        assert!((level.reported(-90.0) + 14.0).abs() < 1e-9);
        speak(&mut level, -40.0, 3600.0);
        assert!((level.reported(-90.0) + 14.0 + MAX_FALL_DB).abs() < 1e-6);
    }
}
