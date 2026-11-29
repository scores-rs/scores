//! Finale's encodings of pitch, duration, key, time and clef, as their
//! [`scores_core`] equivalents.

use finale_scores::details::TupletDef;
use finale_scores::others::KeySigTransposition;
use finale_scores::{edu, key_signature};
use scores_core::{
    BarlineType, Clef, Duration, KeySignature, Mode, NoteValue, Pitch, Step, TimeSignature,
    Transposition, Tuplet,
};

/// EDUs ("ENIGMA durational units") in a quarter note.
pub const EDU_PER_QUARTER: f64 = edu::EDU_PER_QUARTER as f64;

pub fn key_signature(fifths: i8, minor: bool) -> KeySignature {
    KeySignature {
        fifths,
        mode: if minor { Mode::Minor } else { Mode::Major },
    }
}

/// The pitch of a note in a linear key (see
/// [`key_signature::pitch`]).
pub fn pitch(harm_lev: i64, harm_alt: i64, fifths: i8, minor: bool) -> Pitch {
    let p = key_signature::pitch(harm_lev, harm_alt, fifths, minor);
    Pitch::new(Step::ALL[p.step as usize], p.alter, p.octave)
}

/// A symbolic (pre-tuplet) duration. Values longer than a maxima clamp to
/// one, values shorter than a 256th to a 256th.
pub fn duration(dura: i64) -> Duration {
    let (value, dots) = edu::note_value(dura);
    let base = match value {
        32768.. => NoteValue::Maxima,
        16384 => NoteValue::Long,
        8192 => NoteValue::Breve,
        4096 => NoteValue::Whole,
        2048 => NoteValue::Half,
        1024 => NoteValue::Quarter,
        512 => NoteValue::Eighth,
        256 => NoteValue::Sixteenth,
        128 => NoteValue::ThirtySecond,
        64 => NoteValue::SixtyFourth,
        32 => NoteValue::OneHundredTwentyEighth,
        _ => NoteValue::TwoHundredFiftySixth,
    };
    Duration::dotted(base, dots)
}

/// What [`duration`] approximates `dura` as, as a loss name; `None` if
/// the model has its value.
pub fn duration_loss(dura: i64) -> Option<&'static str> {
    match edu::note_value(dura).0 {
        65536.. => Some("notes longer than a maxima, read as maximas"),
        ..16 => Some("notes shorter than a 256th, read as 256ths"),
        _ => None,
    }
}

/// A tuplet's ratio from its `tupletDef`.
pub fn tuplet(def: &TupletDef) -> Option<Tuplet> {
    let (actual, normal) = def.ratio()?;
    Some(Tuplet {
        actual: u8::try_from(actual).ok()?,
        normal: u8::try_from(normal).ok()?,
    })
}

/// Nested tuplets multiply: a triplet inside a quintuplet is 15:8.
pub fn combine_tuplets(outer: Option<Tuplet>, inner: Tuplet) -> Option<Tuplet> {
    let Some(outer) = outer else {
        return Some(inner);
    };
    let actual = outer.actual as i64 * inner.actual as i64;
    let normal = outer.normal as i64 * inner.normal as i64;
    let divisor = gcd(actual, normal);
    Some(Tuplet {
        actual: u8::try_from(actual / divisor).ok()?,
        normal: u8::try_from(normal / divisor).ok()?,
    })
}

fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 {
        a.abs().max(1)
    } else {
        gcd(b, a % b)
    }
}

/// A time signature from a measure's `beats` x `divbeat`.
pub fn time_signature(beats: i64, divbeat: i64) -> Option<TimeSignature> {
    let (beats, beat_type) = edu::time_signature(beats, divbeat)?;
    Some(TimeSignature::new(
        u8::try_from(beats).ok()?,
        u8::try_from(beat_type).ok()?,
    ))
}

/// A clef from its index into Finale's default clef table, for files
/// without one of their own (see [`clef_from_def`]).
pub fn clef(index: i64) -> Clef {
    match index {
        1 => Clef::Alto,
        2 => Clef::Tenor,
        3 => Clef::Bass,
        4 | 12 => Clef::Percussion,
        5 => Clef::TrebleOctaveDown,
        6 => Clef::BassOctaveDown,
        7 => Clef::BaritoneF,
        8 => Clef::FrenchViolin,
        9 => Clef::BaritoneC,
        10 => Clef::MezzoSoprano,
        11 => Clef::Soprano,
        13 => Clef::TrebleOctaveUp,
        14 => Clef::BassOctaveUp,
        15 => Clef::Blank,
        16 | 17 => Clef::Tab,
        _ => Clef::Treble,
    }
}

/// What [`clef`] approximates the clef at `index` as, as a loss name;
/// `None` for one the model has.
pub fn clef_loss(index: i64) -> Option<&'static str> {
    (!(0..=17).contains(&index)).then_some("unknown clefs, read as treble")
}

/// The sign a clef character draws, and the octave its mark shifts by:
/// SMuFL codepoints, or the legacy Maestro font's characters.
fn clef_glyph(character: u32) -> Option<(char, i8)> {
    Some(match character {
        0xE050 => ('G', 0),
        0xE051 => ('G', -2),
        0xE052 => ('G', -1),
        0xE053 => ('G', 1),
        0xE054 => ('G', 2),
        0xE055 => ('G', -1),
        0xE062 => ('F', 0),
        0xE063 => ('F', -2),
        0xE064 => ('F', -1),
        0xE065 => ('F', 1),
        0xE066 => ('F', 2),
        0xE05C => ('C', 0),
        0xE05D => ('C', -1),
        0xE069 | 0xE06A => ('P', 0),
        0xE06D | 0xE06E => ('T', 0),
        // Maestro: & treble, V treble 8vb, ? bass, t bass 8vb, B C clef,
        // / percussion.
        38 => ('G', 0),
        86 => ('G', -1),
        63 => ('F', 0),
        116 => ('F', -1),
        66 => ('C', 0),
        47 => ('P', 0),
        _ => return None,
    })
}

/// A clef from its definition in the file's clef table: the sign its
/// character draws and where it puts middle C. `None` for a shape or a
/// character it doesn't recognize.
pub fn clef_from_def(def: &finale_scores::others::ClefDef) -> Option<Clef> {
    if def.is_shape {
        return None;
    }
    let (sign, glyph_octave) = clef_glyph(def.clef_char)?;
    match sign {
        'P' => return Some(Clef::Percussion),
        'T' => return Some(Clef::Tab),
        _ => {}
    }
    // Middle C's position below the top line for the sign on line `l`
    // (lines 1-5 from the bottom; a step is half a line apart): G4 sits
    // on the G clef's line, F3 on the F clef's, C4 on the C clef's. An
    // octave mark moves middle C seven steps the other way.
    let offset = match sign {
        'G' => -4,
        'F' => 4,
        _ => 0,
    };
    let octaves = [glyph_octave, 0, -1, 1, -2, 2];
    octaves.iter().find_map(|&octave| {
        let base = def.middle_c_pos + 7 * i64::from(octave) - offset;
        if base % 2 != 0 {
            return None;
        }
        let line = u8::try_from(5 + base / 2).ok()?;
        Clef::from_sign_and_line(sign, line, octave)
    })
}

/// A measure's right barline (`<barline>`); absent means none.
pub fn barline(value: Option<&str>) -> BarlineType {
    match value {
        Some("double") => BarlineType::LightLight,
        Some("final") => BarlineType::LightHeavy,
        Some("solid") => BarlineType::Heavy,
        Some("dash") => BarlineType::Dashed,
        Some("partial") => BarlineType::Tick,
        None => BarlineType::NoBarline,
        // "normal", and "custom" (a Shape Designer barline).
        Some(_) => BarlineType::Regular,
    }
}

/// A staff's key-signature transposition as the instrument's
/// written-to-sounding interval.
pub fn transposition(keysig: &KeySigTransposition) -> Option<Transposition> {
    let (diatonic, chromatic) = keysig.sounding_interval()?;
    Some(Transposition {
        diatonic,
        chromatic,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pitches_are_relative_to_the_tonic() {
        // E-flat major: the tonic is E-flat 4, the 4th step up A-flat 4.
        assert_eq!(pitch(0, 0, -3, false), Pitch::new(Step::E, -1, 4));
        assert_eq!(pitch(3, 0, -3, false), Pitch::new(Step::A, -1, 4));
        // A minor: the tonic is A 4; one step down, raised, is G-sharp 4.
        assert_eq!(pitch(-1, 1, 0, true), Pitch::new(Step::G, 1, 4));
    }

    #[test]
    fn durations_count_dots_from_the_top_bit() {
        assert_eq!(duration(1024), Duration::new(NoteValue::Quarter));
        assert_eq!(duration(1536), Duration::dotted(NoteValue::Quarter, 1));
        assert_eq!(duration(3584), Duration::dotted(NoteValue::Half, 2));
        assert_eq!(duration(4096), Duration::new(NoteValue::Whole));
        assert_eq!(duration(8192), Duration::new(NoteValue::Breve));
        assert_eq!(duration(128), Duration::new(NoteValue::ThirtySecond));
        assert_eq!(
            duration(32),
            Duration::new(NoteValue::OneHundredTwentyEighth)
        );
        assert_eq!(duration(8), Duration::new(NoteValue::TwoHundredFiftySixth));
    }

    #[test]
    fn clefs_from_their_definitions() {
        let def = |clef_char, middle_c_pos| finale_scores::others::ClefDef {
            index: 0,
            clef_char,
            middle_c_pos,
            is_shape: false,
        };
        assert_eq!(clef_from_def(&def(0xE050, -10)), Some(Clef::Treble));
        assert_eq!(clef_from_def(&def(0xE050, -12)), Some(Clef::FrenchViolin));
        assert_eq!(
            clef_from_def(&def(0xE052, -3)),
            Some(Clef::TrebleOctaveDown)
        );
        assert_eq!(clef_from_def(&def(0xE062, 2)), Some(Clef::Bass));
        assert_eq!(clef_from_def(&def(0xE062, 0)), Some(Clef::BaritoneF));
        assert_eq!(clef_from_def(&def(0xE05C, -8)), Some(Clef::Soprano));
        assert_eq!(clef_from_def(&def(0xE05C, -6)), Some(Clef::MezzoSoprano));
        assert_eq!(clef_from_def(&def(0xE05C, -4)), Some(Clef::Alto));
        assert_eq!(clef_from_def(&def(0xE05C, 0)), Some(Clef::BaritoneC));
        // Legacy Maestro: & is the treble clef, B the C clef.
        assert_eq!(clef_from_def(&def(38, -10)), Some(Clef::Treble));
        assert_eq!(clef_from_def(&def(66, -2)), Some(Clef::Tenor));
        assert_eq!(clef_from_def(&def(0xE06D, 0)), Some(Clef::Tab));
        assert_eq!(clef_from_def(&def(0x41, -10)), None);
    }

    #[test]
    fn tuplet_ratios() {
        let triplet = Tuplet {
            actual: 3,
            normal: 2,
        };
        let def = TupletDef {
            symbolic_num: 3,
            symbolic_dur: 512,
            ref_num: 1,
            ref_dur: 1024,
            ..Default::default()
        };
        assert_eq!(tuplet(&def), Some(triplet));
        assert_eq!(
            combine_tuplets(Some(triplet), triplet),
            Some(Tuplet {
                actual: 9,
                normal: 4
            })
        );
    }

    #[test]
    fn time_signatures() {
        let ts = |beats, beat_type| Some(TimeSignature::new(beats, beat_type));
        assert_eq!(time_signature(4, 1024), ts(4, 4));
        assert_eq!(time_signature(2, 1536), ts(6, 8));
        assert_eq!(time_signature(300, 1024), None);
    }

    #[test]
    fn transpositions() {
        let clarinet = KeySigTransposition {
            interval: 1,
            adjust: 2,
        };
        assert_eq!(
            transposition(&clarinet),
            Some(Transposition {
                diatonic: -1,
                chromatic: -2
            })
        );
    }
}
