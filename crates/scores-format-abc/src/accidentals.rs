//! ABC's accidental rules (ABC 2.1 §4.2): a note without an accidental
//! takes the key signature's, and an explicit accidental holds for the
//! rest of the bar for notes of the same letter in the same octave.

use scores_core::{Pitch, Step};
use std::collections::HashMap;

/// The order sharps are added to a key signature; flats go the other way.
const SHARP_ORDER: [Step; 7] = [
    Step::F,
    Step::C,
    Step::G,
    Step::D,
    Step::A,
    Step::E,
    Step::B,
];

/// The alteration a key signature of `fifths` gives `step`.
pub(crate) fn key_alter(fifths: i8, step: Step) -> i8 {
    let position = SHARP_ORDER
        .iter()
        .position(|&s| s == step)
        .expect("every step is in the order") as i8;
    if fifths > 0 && position < fifths {
        1
    } else if fifths < 0 && 6 - position < -fifths {
        -1
    } else {
        0
    }
}

/// One voice's accidental state: the key plus the bar's explicit
/// accidentals so far.
#[derive(Debug, Default)]
pub(crate) struct AccidentalState {
    fifths: i8,
    bar: HashMap<(Step, i8), i8>,
}

impl AccidentalState {
    pub(crate) fn new(fifths: i8) -> Self {
        Self {
            fifths,
            bar: HashMap::new(),
        }
    }

    /// A key change; accidentals already in the bar still hold.
    pub(crate) fn set_key(&mut self, fifths: i8) {
        self.fifths = fifths;
    }

    /// A barline: explicit accidentals stop holding.
    pub(crate) fn new_bar(&mut self) {
        self.bar.clear();
    }

    /// The alteration a note of `step`/`octave` without an accidental has.
    pub(crate) fn implied(&self, step: Step, octave: i8) -> i8 {
        self.bar
            .get(&(step, octave))
            .copied()
            .unwrap_or_else(|| key_alter(self.fifths, step))
    }

    /// Reading: a note's alteration from its explicit accidental, if any,
    /// which then holds for the rest of the bar.
    pub(crate) fn read(&mut self, explicit: Option<i8>, step: Step, octave: i8) -> i8 {
        match explicit {
            Some(alter) => {
                self.bar.insert((step, octave), alter);
                alter
            }
            None => self.implied(step, octave),
        }
    }

    /// Writing: the accidental `pitch` needs (`Some(0)` = a natural), or
    /// `None` where the key and the bar so far already give it.
    pub(crate) fn write(&mut self, pitch: Pitch) -> Option<i8> {
        if self.implied(pitch.step, pitch.octave) == pitch.alter {
            return None;
        }
        self.bar.insert((pitch.step, pitch.octave), pitch.alter);
        Some(pitch.alter)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_alters_follow_the_circle_of_fifths() {
        // G major: F#.
        assert_eq!(key_alter(1, Step::F), 1);
        assert_eq!(key_alter(1, Step::C), 0);
        // F major: Bb.
        assert_eq!(key_alter(-1, Step::B), -1);
        assert_eq!(key_alter(-1, Step::E), 0);
        // C# major / Cb major: everything.
        assert!(SHARP_ORDER.iter().all(|&s| key_alter(7, s) == 1));
        assert!(SHARP_ORDER.iter().all(|&s| key_alter(-7, s) == -1));
    }

    #[test]
    fn explicit_accidentals_hold_until_the_bar_ends() {
        let mut state = AccidentalState::new(1);
        assert_eq!(state.read(None, Step::F, 4), 1);
        assert_eq!(state.read(Some(0), Step::F, 4), 0);
        assert_eq!(state.read(None, Step::F, 4), 0);
        // Another octave keeps the key's.
        assert_eq!(state.read(None, Step::F, 5), 1);
        state.new_bar();
        assert_eq!(state.read(None, Step::F, 4), 1);
    }

    #[test]
    fn writing_omits_what_the_key_and_bar_give() {
        let mut state = AccidentalState::new(1);
        assert_eq!(state.write(Pitch::new(Step::F, 1, 4)), None);
        assert_eq!(state.write(Pitch::new(Step::F, 0, 4)), Some(0));
        assert_eq!(state.write(Pitch::new(Step::F, 0, 4)), None);
        assert_eq!(state.write(Pitch::new(Step::F, 1, 4)), Some(1));
    }
}
