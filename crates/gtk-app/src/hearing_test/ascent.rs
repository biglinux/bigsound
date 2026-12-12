//! The hearing test's procedure, apart from the window: each tone found by
//! ascents, as in Hughson-Westlake (ISO 8253-1), and the order of the tones.
//!
//! A tone rises in 5 dB steps until the person presses Heard; it then drops
//! 10 dB and rises again in 2 dB steps. A press where an ascent begins only
//! moves the start 10 dB lower. The second press is the threshold
//! when it lands within 8 dB under or 4 dB over the first; otherwise a third
//! ascent decides, by the median, unless the three spread over 12 dB. The
//! first ear takes 1 kHz again after its six tones, to see the answers hold.
use bigsound_core::correction::{Answer, HEARING_HZ, THRESHOLD_DB};

const FIRST_STEP_DB: f64 = 5.0;
const CONFIRM_STEP_DB: f64 = 2.0;
const DROP_DB: f64 = 10.0;
/// How far a confirming press may land from the first and still confirm it.
const AGREE_DB: (f64, f64) = (-8.0, 4.0);
/// The largest spread of three presses that still gives a threshold.
const SPREAD_DB: f64 = 12.0;
/// How far under the ear's last threshold the next tone starts.
const START_BELOW_DB: f64 = 15.0;
/// A recheck this far from the first answer adds one more.
const RECHECK_DB: f64 = 10.0;
/// Tones heard at the floor before the volume is too high for the test.
const FLOOR_TONES: usize = 3;

/// The order of the bands of [`HEARING_HZ`] in each ear: 1 kHz first, up to
/// 8 kHz, then down to 250 Hz.
pub(super) const ORDER: [usize; 6] = [2, 3, 4, 5, 1, 0];
/// The band the first ear takes again.
const RECHECK: usize = 2;

/// One tone being found.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Ascent {
    level: f64,
    /// Where the ascent in progress began, which a press in the silence
    /// starts again from.
    began: f64,
    presses: Vec<f64>,
}

impl Ascent {
    /// A tone whose first ascent begins at `start` dBFS.
    pub(super) fn new(start: f64) -> Self {
        let start = start.clamp(THRESHOLD_DB.min, THRESHOLD_DB.max);
        Ascent {
            level: start,
            began: start,
            presses: Vec::new(),
        }
    }

    /// The level of the next presentation, in dBFS.
    pub(super) fn level(&self) -> f64 {
        self.level
    }

    /// Whether the person pressed once and the tone is being confirmed.
    pub(super) fn confirming(&self) -> bool {
        !self.presses.is_empty()
    }

    /// A press outside a presentation's window: the ascent starts again.
    pub(super) fn restart(&mut self) {
        self.level = self.began;
    }

    /// The person heard the presentation at [`Self::level`], or did not;
    /// the answer once the tone is found, else `None` and the next level.
    pub(super) fn presented(&mut self, heard: bool) -> Option<Answer> {
        if !heard {
            if self.level >= THRESHOLD_DB.max {
                return Some(if self.presses.is_empty() {
                    Answer::AboveCeiling
                } else {
                    Answer::Unconfirmed
                });
            }
            let step = if self.presses.is_empty() {
                FIRST_STEP_DB
            } else {
                CONFIRM_STEP_DB
            };
            self.level = (self.level + step).min(THRESHOLD_DB.max);
            return None;
        }
        if self.level == self.began && self.level > THRESHOLD_DB.min {
            // Heard where the ascent began: it starts lower, not a press.
            self.level = (self.level - DROP_DB).max(THRESHOLD_DB.min);
            self.began = self.level;
            return None;
        }
        self.presses.push(self.level);
        let answer = match self.presses.as_slice() {
            [_] => None,
            [first, second] => {
                let moved = second - first;
                (AGREE_DB.0..=AGREE_DB.1)
                    .contains(&moved)
                    .then(|| found(*second))
            }
            presses => {
                let mut sorted = presses.to_vec();
                sorted.sort_by(f64::total_cmp);
                let spread = sorted[sorted.len() - 1] - sorted[0];
                Some(if spread > SPREAD_DB {
                    Answer::Unconfirmed
                } else {
                    found(sorted[sorted.len() / 2])
                })
            }
        };
        if answer.is_none() {
            self.level = (self.level - DROP_DB).max(THRESHOLD_DB.min);
            self.began = self.level;
        }
        answer
    }
}

/// A threshold found at `level`: at the floor, the floor's answer.
fn found(level: f64) -> Answer {
    if level <= THRESHOLD_DB.min {
        Answer::AtOrBelowFloor
    } else {
        Answer::Heard(level)
    }
}

/// What the test does after a tone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum After {
    /// The next tone, in the same ear.
    Next,
    /// The first ear is done: the other one next.
    OtherEar,
    /// The first two tones of `ear` got no answer: the person checks the
    /// headphones or goes on.
    NothingHeard { ear: usize },
    /// Too many tones heard at the floor: back to the volume.
    TooLoud,
    /// Every tone is found.
    Done,
}

/// The whole test: which tone plays, and what each ear answered.
#[derive(Clone, Debug)]
pub(super) struct Session {
    /// The ear tested first, 0 the left.
    first: usize,
    /// Tones done, the recheck among them.
    done: usize,
    /// The first ear's 1 kHz answers after the first: the recheck and the
    /// one more a recheck far off adds.
    rechecks: Vec<Answer>,
    results: [[Option<Answer>; 6]; 2],
    /// The person chose to go on although an ear answered nothing.
    accepted_silence: [bool; 2],
}

impl Session {
    /// A test that starts with `first`, 0 the left ear.
    pub(super) fn new(first: usize) -> Self {
        Session {
            first,
            done: 0,
            rechecks: Vec::new(),
            results: [[None; 6]; 2],
            accepted_silence: [false; 2],
        }
    }

    /// How many tones the first ear takes now: six, the recheck, and one
    /// more when the recheck was far off.
    fn first_ear_tones(&self) -> usize {
        6 + 1 + usize::from(self.extra_recheck())
    }

    fn extra_recheck(&self) -> bool {
        let first = self.results[self.first][RECHECK].and_then(threshold);
        let again = self.rechecks.first().copied().and_then(threshold);
        matches!((first, again), (Some(a), Some(b)) if (a - b).abs() >= RECHECK_DB)
    }

    /// The tone that plays now: its ear and band; `None` once done.
    pub(super) fn tone(&self) -> Option<(usize, usize)> {
        let firsts = self.first_ear_tones();
        if self.done < 6 {
            return Some((self.first, ORDER[self.done]));
        }
        if self.done < firsts {
            return Some((self.first, RECHECK));
        }
        let second = self.done - firsts;
        (second < 6).then(|| (1 - self.first, ORDER[second]))
    }

    /// The tone's number in its ear and how many that ear takes, as the
    /// window counts them: "Som 3 de 7".
    pub(super) fn count(&self) -> (usize, usize) {
        let firsts = self.first_ear_tones();
        if self.done < firsts {
            (self.done + 1, firsts)
        } else {
            (self.done - firsts + 1, 6)
        }
    }

    /// The share of the test done, 0 to 1.
    pub(super) fn progress(&self) -> f64 {
        self.done as f64 / (self.first_ear_tones() + 6) as f64
    }

    /// Where the tone that plays now starts: 15 dB under the ear's last
    /// threshold, or at the floor for its first.
    pub(super) fn start(&self) -> f64 {
        let Some((ear, _)) = self.tone() else {
            return THRESHOLD_DB.min;
        };
        let ear_done = if ear == self.first {
            self.done.min(6)
        } else {
            self.done - self.first_ear_tones()
        };
        let last = ear_done
            .checked_sub(1)
            .and_then(|at| self.results[ear][ORDER[at]])
            .and_then(threshold);
        last.map_or(THRESHOLD_DB.min, |last| last - START_BELOW_DB)
    }

    /// The tone that played now found `answer`; what comes next.
    pub(super) fn record(&mut self, answer: Answer) -> After {
        let Some((ear, band)) = self.tone() else {
            return After::Done;
        };
        let rechecking = ear == self.first && self.done >= 6;
        if rechecking {
            self.rechecks.push(answer);
        } else {
            self.results[ear][band] = Some(answer);
        }
        self.done += 1;
        let floor = self
            .results
            .iter()
            .flatten()
            .filter(|answer| **answer == Some(Answer::AtOrBelowFloor))
            .count();
        if floor >= FLOOR_TONES {
            return After::TooLoud;
        }
        let ear_done = if ear == self.first {
            self.done
        } else {
            self.done - self.first_ear_tones()
        };
        let silent = |at: usize| self.results[ear][ORDER[at]] == Some(Answer::AboveCeiling);
        if ear_done == 2 && !rechecking && !self.accepted_silence[ear] && silent(0) && silent(1) {
            return After::NothingHeard { ear };
        }
        match self.tone() {
            None => After::Done,
            Some((next, _)) if next != ear => After::OtherEar,
            Some(_) => After::Next,
        }
    }

    /// The person checked the headphones: `ear`'s tones start again.
    pub(super) fn retry_ear(&mut self, ear: usize) {
        self.results[ear] = [None; 6];
        self.done = if ear == self.first {
            0
        } else {
            self.first_ear_tones()
        };
    }

    /// The person goes on although `ear` answered nothing so far.
    pub(super) fn accept_silence(&mut self, ear: usize) {
        self.accepted_silence[ear] = true;
    }

    /// The answers, left ear then right, once every tone is found: the
    /// first ear's 1 kHz is the midpoint of its two answers when they lie
    /// under [`RECHECK_DB`] apart, else the median of three, else
    /// unconfirmed.
    pub(super) fn results(&self) -> Option<[[Answer; 6]; 2]> {
        let mut results = [[Answer::Unconfirmed; 6]; 2];
        for (ear, answers) in self.results.iter().enumerate() {
            for (band, answer) in answers.iter().enumerate() {
                results[ear][band] = (*answer)?;
            }
        }
        if self.tone().is_some() {
            return None;
        }
        let mut all: Vec<Answer> = vec![results[self.first][RECHECK]];
        all.extend(&self.rechecks);
        results[self.first][RECHECK] = combine(&all);
        Some(results)
    }
}

/// The threshold of an answer, `None` when unconfirmed.
fn threshold(answer: Answer) -> Option<f64> {
    match answer {
        Answer::Heard(db) => Some(db),
        Answer::AtOrBelowFloor => Some(THRESHOLD_DB.min),
        Answer::AboveCeiling => Some(THRESHOLD_DB.max),
        Answer::Unconfirmed => None,
    }
}

/// One answer from a tone heard two or three times.
fn combine(answers: &[Answer]) -> Answer {
    let mut levels: Vec<f64> = answers
        .iter()
        .filter_map(|answer| threshold(*answer))
        .collect();
    levels.sort_by(f64::total_cmp);
    match levels.as_slice() {
        [] => Answer::Unconfirmed,
        [one] => found(*one),
        [low, high] if high - low < RECHECK_DB => found(f64::midpoint(*low, *high)),
        [_, _] => Answer::Unconfirmed,
        three => found(three[three.len() / 2]),
    }
}

/// The tone at `band` of [`HEARING_HZ`], in Hz, for the tone generator.
pub(super) fn pitch(band: usize) -> f32 {
    HEARING_HZ[band] as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run `ascent` against a listener who hears from `threshold` up.
    fn listen(mut ascent: Ascent, threshold: f64) -> (Answer, Vec<f64>) {
        let mut played = Vec::new();
        loop {
            played.push(ascent.level());
            if let Some(answer) = ascent.presented(ascent.level() >= threshold) {
                return (answer, played);
            }
        }
    }

    /// A steady listener who hears from −61 dBFS: 5 dB steps up to the
    /// first press at −60, a 10 dB drop, 2 dB steps up to the second press,
    /// at −60 again, the threshold.
    #[test]
    fn a_tone_is_found_and_confirmed() {
        let (answer, played) = listen(Ascent::new(-80.0), -61.0);
        assert_eq!(answer, Answer::Heard(-60.0));
        let wanted = [
            -80.0, -75.0, -70.0, -65.0, -60.0, -70.0, -68.0, -66.0, -64.0, -62.0, -60.0,
        ];
        assert_eq!(played, wanted);
    }

    /// A tone that starts loud enough to hear, as after a worse tone, goes
    /// down 10 dB at a time until it is not heard before it rises: a press at
    /// the start of an ascent counts no answer (Hughson-Westlake).
    #[test]
    fn a_start_heard_goes_down_first() {
        let (answer, _) = listen(Ascent::new(-35.0), -70.0);
        assert_eq!(answer, Answer::Heard(-70.0));
    }

    /// A second press too far from the first asks a third ascent: the median
    /// decides, unless the three spread over 12 dB.
    #[test]
    fn disagreeing_presses() {
        let mut ascent = Ascent::new(-55.0);
        assert_eq!(ascent.presented(false), None);
        assert_eq!(ascent.presented(true), None);
        assert_eq!(ascent.level(), -60.0);
        for _ in 0..8 {
            assert_eq!(ascent.presented(false), None);
        }
        // −60 up to −44: 6 dB over the first press, too far.
        assert_eq!(ascent.level(), -44.0);
        assert_eq!(ascent.presented(true), None);
        assert_eq!(ascent.level(), -54.0);
        ascent.presented(false);
        assert_eq!(ascent.presented(true), Some(Answer::Heard(-50.0)));
        // Presses at −50, −36 and −54 spread over 12 dB.
        let mut wild = Ascent::new(-55.0);
        wild.presented(false);
        wild.presented(true);
        for _ in 0..12 {
            wild.presented(false);
        }
        assert_eq!(wild.level(), -36.0);
        assert_eq!(wild.presented(true), None);
        // Heard where the next ascent begins: it begins 10 dB lower.
        assert_eq!(wild.presented(true), None);
        assert_eq!(wild.level(), -56.0);
        wild.presented(false);
        assert_eq!(wild.presented(true), Some(Answer::Unconfirmed));
    }

    /// No press up to the ceiling; heard at the floor twice; a press in
    /// the silence starts the ascent again.
    #[test]
    fn answers_at_the_ends() {
        let (answer, played) = listen(Ascent::new(-40.0), 0.0);
        assert_eq!(answer, Answer::AboveCeiling);
        assert_eq!(played, [-40.0, -35.0, -30.0, -25.0, -20.0]);
        assert_eq!(listen(Ascent::new(-80.0), -90.0).0, Answer::AtOrBelowFloor);
        let mut ascent = Ascent::new(-70.0);
        ascent.presented(false);
        ascent.presented(false);
        ascent.restart();
        assert_eq!(ascent.level(), -70.0);
    }

    /// Answer every tone of `session` from `ears`' thresholds by band.
    fn run(session: &mut Session, ears: [[f64; 6]; 2]) -> Vec<After> {
        let mut afters = Vec::new();
        while let Some((ear, band)) = session.tone() {
            let (answer, _) = listen(Ascent::new(session.start()), ears[ear][band]);
            let after = session.record(answer);
            afters.push(after);
            match after {
                After::NothingHeard { ear } => session.accept_silence(ear),
                After::TooLoud => break,
                After::Next | After::OtherEar | After::Done => {}
            }
        }
        afters
    }

    /// The left ear's six tones, its 1 kHz again, then the right ear's six:
    /// "Som 7 de 7" ends the first ear.
    #[test]
    fn the_order_and_the_recheck() {
        let mut session = Session::new(0);
        let mut seen = Vec::new();
        while let Some(tone) = session.tone() {
            seen.push((tone, session.count()));
            session.record(Answer::Heard(-60.0));
        }
        let tones: Vec<(usize, usize)> = seen.iter().map(|(tone, _)| *tone).collect();
        assert_eq!(
            tones,
            [
                (0, 2),
                (0, 3),
                (0, 4),
                (0, 5),
                (0, 1),
                (0, 0),
                (0, 2),
                (1, 2),
                (1, 3),
                (1, 4),
                (1, 5),
                (1, 1),
                (1, 0)
            ]
        );
        assert_eq!(seen[6].1, (7, 7));
        assert_eq!(seen[7].1, (1, 6));
        let results = session.results().unwrap();
        assert_eq!(results, [[Answer::Heard(-60.0); 6]; 2]);
    }

    /// A recheck 10 dB off adds one more 1 kHz tone, and the median of the
    /// three is the answer.
    #[test]
    fn a_far_recheck_adds_one() {
        let mut session = Session::new(0);
        for answer in [-60.0, -60.0, -60.0, -60.0, -60.0, -60.0, -48.0] {
            session.record(Answer::Heard(answer));
        }
        assert_eq!(session.tone(), Some((0, 2)));
        assert_eq!(session.count(), (8, 8));
        session.record(Answer::Heard(-58.0));
        assert_eq!(session.tone(), Some((1, 2)));
        while session.tone().is_some() {
            session.record(Answer::Heard(-60.0));
        }
        assert_eq!(session.results().unwrap()[0][2], Answer::Heard(-58.0));
    }

    /// An ear that answers nothing at its first two tones is asked about
    /// once; going on keeps the test.
    #[test]
    fn nothing_heard_in_one_ear() {
        let mut session = Session::new(0);
        let afters = run(&mut session, [[-60.0; 6], [0.0; 6]]);
        let asked: Vec<&After> = afters
            .iter()
            .filter(|after| matches!(after, After::NothingHeard { .. }))
            .collect();
        assert_eq!(asked, [&After::NothingHeard { ear: 1 }]);
        assert_eq!(afters.last(), Some(&After::Done));
        assert_eq!(session.results().unwrap()[1], [Answer::AboveCeiling; 6]);
    }

    /// Three tones heard at the floor: the volume is too high.
    #[test]
    fn too_loud_for_the_test() {
        let mut session = Session::new(0);
        let afters = run(&mut session, [[-95.0; 6], [-95.0; 6]]);
        assert_eq!(afters.last(), Some(&After::TooLoud));
        assert_eq!(afters.len(), 3);
    }

    /// Each tone starts 15 dB under the ear's last threshold; an ear's first
    /// at the floor.
    #[test]
    fn where_tones_start() {
        let mut session = Session::new(0);
        assert_eq!(session.start(), -80.0);
        session.record(Answer::Heard(-50.0));
        assert_eq!(session.start(), -65.0);
        for _ in 0..6 {
            session.record(Answer::Heard(-50.0));
        }
        assert_eq!(session.tone(), Some((1, 2)));
        assert_eq!(session.start(), -80.0);
    }
}
