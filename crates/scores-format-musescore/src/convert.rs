//! Value mappings between the `guitarpro` crate's optimized model and
//! [`scores_core`]'s.

use guitarpro::model::optimized::beat::{
    Duration as OptDuration, Dynamic as OptDynamic, Slur as OptSlur, SlurKind as OptSlurKind,
    Tuplet as OptTuplet,
};
use guitarpro::model::optimized::effect::HairpinKind;
use guitarpro::model::optimized::global::Transpose as OptTranspose;
use guitarpro::model::optimized::metadata::{
    ChordSymbol as OptChordSymbol, KeySignature as OptKeySignature, Mode as OptMode,
};
use guitarpro::model::optimized::note::{
    Articulation as OptArticulation, NoteValue as OptNoteValue, Notehead as OptNotehead,
    Ornament as OptOrnament, Pitch as OptPitch, PitchStep as OptPitchStep,
};
use guitarpro::model::optimized::timeline::{BarlineStyle, JumpKind};
use guitarpro::model::optimized::track::Clef as OptClef;
use scores_core::{
    Articulation, BarlineType, ChordKind, ChordRoot, ChordSymbol, Clef, Duration, Dynamic,
    KeySignature, Mode, Navigation, NoteValue, Notehead, Ornament, Pitch, Slur, Step, Technical,
    Transposition, Wedge,
};

pub(crate) fn note_value_to_model(value: OptNoteValue) -> NoteValue {
    match value {
        OptNoteValue::Whole => NoteValue::Whole,
        OptNoteValue::Half => NoteValue::Half,
        OptNoteValue::Quarter => NoteValue::Quarter,
        OptNoteValue::Eighth => NoteValue::Eighth,
        OptNoteValue::Sixteenth => NoteValue::Sixteenth,
        OptNoteValue::ThirtySecond => NoteValue::ThirtySecond,
        OptNoteValue::SixtyFourth => NoteValue::SixtyFourth,
        OptNoteValue::HundredTwentyEighth => NoteValue::OneHundredTwentyEighth,
        OptNoteValue::Other(_) => NoteValue::TwoHundredFiftySixth,
    }
}

pub(crate) fn note_value_to_optimized(value: NoteValue) -> OptNoteValue {
    match value {
        NoteValue::Maxima | NoteValue::Long | NoteValue::Breve | NoteValue::Whole => {
            OptNoteValue::Whole
        }
        NoteValue::Half => OptNoteValue::Half,
        NoteValue::Quarter => OptNoteValue::Quarter,
        NoteValue::Eighth => OptNoteValue::Eighth,
        NoteValue::Sixteenth => OptNoteValue::Sixteenth,
        NoteValue::ThirtySecond => OptNoteValue::ThirtySecond,
        NoteValue::SixtyFourth => OptNoteValue::SixtyFourth,
        NoteValue::OneHundredTwentyEighth | NoteValue::TwoHundredFiftySixth => {
            OptNoteValue::HundredTwentyEighth
        }
    }
}

pub(crate) fn duration_to_model(d: &OptDuration) -> Duration {
    Duration {
        base: note_value_to_model(d.base),
        dots: d.dots,
        tuplet: d.tuplet.map(|t| scores_core::Tuplet {
            actual: t.actual,
            normal: t.normal,
        }),
    }
}

pub(crate) fn duration_to_optimized(d: &Duration) -> OptDuration {
    OptDuration {
        base: note_value_to_optimized(d.base),
        dots: d.dots,
        tuplet: d.tuplet.map(|t| OptTuplet {
            actual: t.actual,
            normal: t.normal,
        }),
    }
}

pub(crate) fn step_to_optimized(step: Step) -> OptPitchStep {
    match step {
        Step::A => OptPitchStep::A,
        Step::B => OptPitchStep::B,
        Step::C => OptPitchStep::C,
        Step::D => OptPitchStep::D,
        Step::E => OptPitchStep::E,
        Step::F => OptPitchStep::F,
        Step::G => OptPitchStep::G,
    }
}

pub(crate) fn step_from_optimized(step: OptPitchStep) -> Step {
    match step {
        OptPitchStep::A => Step::A,
        OptPitchStep::B => Step::B,
        OptPitchStep::C => Step::C,
        OptPitchStep::D => Step::D,
        OptPitchStep::E => Step::E,
        OptPitchStep::F => Step::F,
        OptPitchStep::G => Step::G,
    }
}

pub(crate) fn pitch_to_model(p: OptPitch) -> Pitch {
    Pitch::new(step_from_optimized(p.step), p.alter, p.octave as i8)
}

pub(crate) fn pitch_to_optimized(p: Pitch) -> OptPitch {
    OptPitch {
        step: step_to_optimized(p.step),
        alter: p.alter,
        octave: p.octave.clamp(0, 9) as u8,
    }
}

pub(crate) fn clef_to_model(clef: OptClef) -> Clef {
    match clef {
        OptClef::Treble => Clef::Treble,
        OptClef::Tab => Clef::Tab,
        OptClef::Bass => Clef::Bass,
        OptClef::Alto => Clef::Alto,
        OptClef::Tenor => Clef::Tenor,
        OptClef::Percussion => Clef::Percussion,
        OptClef::Treble8vb => Clef::TrebleOctaveDown,
        OptClef::Treble8va => Clef::TrebleOctaveUp,
        OptClef::Bass8vb => Clef::BassOctaveDown,
        OptClef::Bass8va => Clef::BassOctaveUp,
    }
}

/// Clefs the converter has no sign for become the nearest one it has.
pub(crate) fn clef_to_optimized(clef: Clef) -> OptClef {
    if clef == Clef::Tab {
        return OptClef::Tab;
    }
    match scores_core::nearest_classic_clef(clef) {
        Clef::Treble => OptClef::Treble,
        Clef::Bass => OptClef::Bass,
        Clef::Alto => OptClef::Alto,
        Clef::Tenor => OptClef::Tenor,
        Clef::Percussion => OptClef::Percussion,
        Clef::TrebleOctaveDown => OptClef::Treble8vb,
        Clef::TrebleOctaveUp => OptClef::Treble8va,
        Clef::BassOctaveDown => OptClef::Bass8vb,
        Clef::BassOctaveUp => OptClef::Bass8va,
        _ => OptClef::Treble,
    }
}

/// Canonical (step, alter) spelling for a major-key tonic at each
/// circle-of-fifths position, `-7..=7` (Cb major .. C# major).
const MAJOR_TONICS: [(Step, i8, i8); 15] = [
    (Step::C, -1, -7),
    (Step::G, -1, -6),
    (Step::D, -1, -5),
    (Step::A, -1, -4),
    (Step::E, -1, -3),
    (Step::B, -1, -2),
    (Step::F, 0, -1),
    (Step::C, 0, 0),
    (Step::G, 0, 1),
    (Step::D, 0, 2),
    (Step::A, 0, 3),
    (Step::E, 0, 4),
    (Step::B, 0, 5),
    (Step::F, 1, 6),
    (Step::C, 1, 7),
];

fn fifths_for_major_tonic(step: Step, alter: i8) -> i8 {
    MAJOR_TONICS
        .iter()
        .find(|&&(s, a, _)| s == step && a == alter)
        .map(|&(_, _, f)| f)
        .unwrap_or(0)
}

fn major_tonic_for_fifths(fifths: i8) -> (Step, i8) {
    MAJOR_TONICS
        .iter()
        .find(|&&(_, _, f)| f == fifths)
        .map(|&(s, a, _)| (s, a))
        .unwrap_or((Step::C, 0))
}

/// Circle-of-fifths distance of each church mode from Ionian (major) on the
/// same tonic - e.g. Mixolydian is a fifth flatter than major on the same
/// root, Lydian a fifth sharper. Our own model only distinguishes
/// Major/Minor, so every other mode is folded into whichever fifths count
/// this produces (still musically correct - it's the same key signature -
/// just without the modal name).
fn modal_offset(mode: OptMode) -> i8 {
    match mode {
        OptMode::Lydian => 1,
        OptMode::Major => 0,
        OptMode::Mixolydian => -1,
        OptMode::Dorian => -2,
        OptMode::Minor => -3,
        OptMode::Phrygian => -4,
        OptMode::Locrian => -5,
    }
}

pub(crate) fn key_signature_to_model(k: OptKeySignature) -> KeySignature {
    let base = fifths_for_major_tonic(step_from_optimized(k.root.step), k.root.alter);
    let fifths = (base + modal_offset(k.mode)).clamp(-7, 7);
    let mode = if k.mode == OptMode::Minor {
        Mode::Minor
    } else {
        Mode::Major
    };
    KeySignature { fifths, mode }
}

pub(crate) fn key_signature_to_optimized(k: KeySignature) -> OptKeySignature {
    let minor = k.mode.major_or_minor() == Mode::Minor;
    // The relative-minor tonic at fifths `f` is the major tonic at `f + 3`
    // (a minor third up) - same key signature, different starting pitch.
    let lookup_fifths = if minor {
        (k.fifths + 3).clamp(-7, 7)
    } else {
        k.fifths
    };
    let (step, alter) = major_tonic_for_fifths(lookup_fifths);
    OptKeySignature {
        root: OptPitch {
            step: step_to_optimized(step),
            alter,
            octave: 4,
        },
        mode: if minor {
            OptMode::Minor
        } else {
            OptMode::Major
        },
    }
}

// ---------------------------------------------------------------------------
// Notation
// ---------------------------------------------------------------------------

pub(crate) fn dynamic_to_model(dynamic: &OptDynamic) -> Dynamic {
    match dynamic {
        OptDynamic::PPPPPP => Dynamic::Pppppp,
        OptDynamic::PPPPP => Dynamic::Ppppp,
        OptDynamic::PPPP => Dynamic::Pppp,
        OptDynamic::PPP => Dynamic::Ppp,
        OptDynamic::PP => Dynamic::Pp,
        OptDynamic::P => Dynamic::P,
        OptDynamic::MP => Dynamic::Mp,
        OptDynamic::MF => Dynamic::Mf,
        OptDynamic::F => Dynamic::F,
        OptDynamic::FF => Dynamic::Ff,
        OptDynamic::FFF => Dynamic::Fff,
        OptDynamic::FFFF => Dynamic::Ffff,
        OptDynamic::FFFFF => Dynamic::Fffff,
        OptDynamic::FFFFFF => Dynamic::Ffffff,
        OptDynamic::FP => Dynamic::Fp,
        OptDynamic::PF => Dynamic::Pf,
        OptDynamic::SF => Dynamic::Sf,
        OptDynamic::SFP => Dynamic::Sfp,
        OptDynamic::SFPP => Dynamic::Sfpp,
        OptDynamic::SFZ => Dynamic::Sfz,
        OptDynamic::SFF => Dynamic::Other("sff".into()),
        OptDynamic::SFFZ => Dynamic::Sffz,
        OptDynamic::SFZP => Dynamic::Sfzp,
        OptDynamic::RF => Dynamic::Rf,
        OptDynamic::RFZ => Dynamic::Rfz,
        OptDynamic::FZ => Dynamic::Fz,
        OptDynamic::N => Dynamic::N,
        OptDynamic::Other(text) => Dynamic::Other(text.clone()),
    }
}

pub(crate) fn dynamic_to_optimized(dynamic: &Dynamic) -> OptDynamic {
    match dynamic {
        Dynamic::Pppppp => OptDynamic::PPPPPP,
        Dynamic::Ppppp => OptDynamic::PPPPP,
        Dynamic::Pppp => OptDynamic::PPPP,
        Dynamic::Ppp => OptDynamic::PPP,
        Dynamic::Pp => OptDynamic::PP,
        Dynamic::P => OptDynamic::P,
        Dynamic::Mp => OptDynamic::MP,
        Dynamic::Mf => OptDynamic::MF,
        Dynamic::F => OptDynamic::F,
        Dynamic::Ff => OptDynamic::FF,
        Dynamic::Fff => OptDynamic::FFF,
        Dynamic::Ffff => OptDynamic::FFFF,
        Dynamic::Fffff => OptDynamic::FFFFF,
        Dynamic::Ffffff => OptDynamic::FFFFFF,
        Dynamic::Fp => OptDynamic::FP,
        Dynamic::Pf => OptDynamic::PF,
        Dynamic::Sf => OptDynamic::SF,
        Dynamic::Sfp => OptDynamic::SFP,
        Dynamic::Sfpp => OptDynamic::SFPP,
        Dynamic::Sfz => OptDynamic::SFZ,
        Dynamic::Sffz => OptDynamic::SFFZ,
        Dynamic::Sfzp => OptDynamic::SFZP,
        Dynamic::Rf => OptDynamic::RF,
        Dynamic::Rfz => OptDynamic::RFZ,
        Dynamic::Fz => OptDynamic::FZ,
        Dynamic::N => OptDynamic::N,
        Dynamic::Other(text) if text == "sff" => OptDynamic::SFF,
        Dynamic::Other(text) => OptDynamic::Other(text.clone()),
    }
}

/// `None` for a fermata, which the model keeps apart.
pub(crate) fn articulation_to_model(articulation: &OptArticulation) -> Option<Articulation> {
    Some(match articulation {
        OptArticulation::Staccato => Articulation::Staccato,
        OptArticulation::Accent => Articulation::Accent,
        OptArticulation::Tenuto => Articulation::Tenuto,
        OptArticulation::Marcato => Articulation::StrongAccent,
        OptArticulation::DetachedLegato => Articulation::DetachedLegato,
        OptArticulation::Staccatissimo => Articulation::Staccatissimo,
        OptArticulation::Spiccato => Articulation::Spiccato,
        OptArticulation::Scoop => Articulation::Scoop,
        OptArticulation::Plop => Articulation::Plop,
        OptArticulation::Doit => Articulation::Doit,
        OptArticulation::Falloff => Articulation::Falloff,
        OptArticulation::BreathMark => Articulation::BreathMark,
        OptArticulation::Caesura => Articulation::Caesura,
        OptArticulation::Stress => Articulation::Stress,
        OptArticulation::Unstress => Articulation::Unstress,
        OptArticulation::SoftAccent => Articulation::SoftAccent,
        OptArticulation::Other(symbol) => Articulation::Other(symbol.clone()),
        OptArticulation::Fermata => return None,
    })
}

pub(crate) fn articulation_to_optimized(articulation: &Articulation) -> OptArticulation {
    match articulation {
        Articulation::Staccato => OptArticulation::Staccato,
        Articulation::Accent => OptArticulation::Accent,
        Articulation::Tenuto => OptArticulation::Tenuto,
        Articulation::StrongAccent => OptArticulation::Marcato,
        Articulation::DetachedLegato => OptArticulation::DetachedLegato,
        Articulation::Staccatissimo => OptArticulation::Staccatissimo,
        Articulation::Spiccato => OptArticulation::Spiccato,
        Articulation::Scoop => OptArticulation::Scoop,
        Articulation::Plop => OptArticulation::Plop,
        Articulation::Doit => OptArticulation::Doit,
        Articulation::Falloff => OptArticulation::Falloff,
        Articulation::BreathMark => OptArticulation::BreathMark,
        Articulation::Caesura => OptArticulation::Caesura,
        Articulation::Stress => OptArticulation::Stress,
        Articulation::Unstress => OptArticulation::Unstress,
        Articulation::SoftAccent => OptArticulation::SoftAccent,
        Articulation::Other(symbol) => OptArticulation::Other(symbol.clone()),
    }
}

pub(crate) fn ornament_to_model(ornament: &OptOrnament) -> Ornament {
    match ornament {
        OptOrnament::Trill => Ornament::TrillMark,
        OptOrnament::Turn => Ornament::Turn,
        OptOrnament::DelayedTurn => Ornament::DelayedTurn,
        OptOrnament::InvertedTurn => Ornament::InvertedTurn,
        OptOrnament::DelayedInvertedTurn => Ornament::DelayedInvertedTurn,
        OptOrnament::VerticalTurn => Ornament::VerticalTurn,
        OptOrnament::InvertedVerticalTurn => Ornament::InvertedVerticalTurn,
        OptOrnament::Mordent => Ornament::Mordent,
        OptOrnament::InvertedMordent { .. } => Ornament::InvertedMordent,
        OptOrnament::Shake => Ornament::Shake,
        OptOrnament::Tremolo(strokes) => Ornament::Tremolo(*strokes),
        OptOrnament::WavyLine => Ornament::WavyLine,
        OptOrnament::Schleifer => Ornament::Schleifer,
        OptOrnament::Haydn => Ornament::Haydn,
        OptOrnament::Other(symbol) => Ornament::Other(symbol.clone()),
    }
}

pub(crate) fn ornament_to_optimized(ornament: &Ornament) -> OptOrnament {
    match ornament {
        Ornament::TrillMark => OptOrnament::Trill,
        Ornament::Turn => OptOrnament::Turn,
        Ornament::DelayedTurn => OptOrnament::DelayedTurn,
        Ornament::InvertedTurn => OptOrnament::InvertedTurn,
        Ornament::DelayedInvertedTurn => OptOrnament::DelayedInvertedTurn,
        Ornament::VerticalTurn => OptOrnament::VerticalTurn,
        Ornament::InvertedVerticalTurn => OptOrnament::InvertedVerticalTurn,
        Ornament::Mordent => OptOrnament::Mordent,
        Ornament::InvertedMordent => OptOrnament::InvertedMordent { long: false },
        Ornament::Shake => OptOrnament::Shake,
        // A two-note tremolo (reported lost) as one note's.
        Ornament::Tremolo(strokes) | Ornament::TremoloPair(strokes) => {
            OptOrnament::Tremolo(*strokes)
        }
        Ornament::WavyLine => OptOrnament::WavyLine,
        Ornament::Schleifer => OptOrnament::Schleifer,
        Ornament::Haydn => OptOrnament::Haydn,
        Ornament::Other(symbol) => OptOrnament::Other(symbol.clone()),
    }
}

pub(crate) fn wedge_to_model(kind: HairpinKind) -> Wedge {
    match kind {
        HairpinKind::CrescendoStart => Wedge::CrescendoStart,
        HairpinKind::DecrescendoStart => Wedge::DiminuendoStart,
        HairpinKind::Stop => Wedge::Stop,
    }
}

pub(crate) fn wedge_to_optimized(wedge: Wedge) -> HairpinKind {
    match wedge {
        Wedge::CrescendoStart => HairpinKind::CrescendoStart,
        Wedge::DiminuendoStart => HairpinKind::DecrescendoStart,
        Wedge::Stop => HairpinKind::Stop,
    }
}

/// A chord symbol's root as a pitch class (in octave 4).
fn root_to_optimized(root: ChordRoot) -> OptPitch {
    pitch_to_optimized(Pitch::new(root.step, root.alter, 4))
}

fn root_to_model(root: OptPitch) -> ChordRoot {
    ChordRoot::new(step_from_optimized(root.step), root.alter)
}

pub(crate) fn chord_symbol_to_model(chord: &OptChordSymbol) -> ChordSymbol {
    let Some(root) = chord.root else {
        return ChordSymbol::no_chord();
    };
    ChordSymbol {
        root: root_to_model(root),
        kind: ChordKind::from_suffix(&chord.kind),
        bass: chord.bass.map(root_to_model),
    }
}

pub(crate) fn chord_symbol_to_optimized(chord: &ChordSymbol) -> OptChordSymbol {
    let no_chord = chord.kind == ChordKind::NoChord;
    OptChordSymbol {
        root: (!no_chord).then(|| root_to_optimized(chord.root)),
        kind: if no_chord {
            "N.C.".to_string()
        } else {
            chord.kind.suffix().to_string()
        },
        bass: chord.bass.filter(|_| !no_chord).map(root_to_optimized),
        inversion: None,
        degrees: Vec::new(),
        frame: None,
    }
}

pub(crate) fn barline_to_model(style: BarlineStyle) -> BarlineType {
    match style {
        BarlineStyle::Regular => BarlineType::Regular,
        BarlineStyle::Dotted => BarlineType::Dotted,
        BarlineStyle::Dashed => BarlineType::Dashed,
        BarlineStyle::Heavy => BarlineType::Heavy,
        BarlineStyle::LightLight => BarlineType::LightLight,
        BarlineStyle::LightHeavy => BarlineType::LightHeavy,
        BarlineStyle::HeavyLight => BarlineType::HeavyLight,
        BarlineStyle::HeavyHeavy => BarlineType::HeavyHeavy,
        BarlineStyle::Tick => BarlineType::Tick,
        BarlineStyle::Short => BarlineType::Short,
        BarlineStyle::None => BarlineType::NoBarline,
    }
}

pub(crate) fn barline_to_optimized(kind: BarlineType) -> BarlineStyle {
    match kind {
        BarlineType::Regular => BarlineStyle::Regular,
        BarlineType::Dotted => BarlineStyle::Dotted,
        BarlineType::Dashed => BarlineStyle::Dashed,
        BarlineType::Heavy => BarlineStyle::Heavy,
        BarlineType::LightLight => BarlineStyle::LightLight,
        BarlineType::LightHeavy => BarlineStyle::LightHeavy,
        BarlineType::HeavyLight => BarlineStyle::HeavyLight,
        BarlineType::HeavyHeavy => BarlineStyle::HeavyHeavy,
        BarlineType::LightHeavyLight => BarlineStyle::LightLight,
        BarlineType::Tick => BarlineStyle::Tick,
        BarlineType::Short => BarlineStyle::Short,
        BarlineType::NoBarline => BarlineStyle::None,
    }
}

/// `None` for repeats, which the model keeps on the barline.
pub(crate) fn navigation_to_model(kind: JumpKind) -> Option<Navigation> {
    Some(match kind {
        JumpKind::Segno => Navigation::Segno,
        JumpKind::Coda => Navigation::Coda,
        JumpKind::DaCapo => Navigation::DaCapo,
        JumpKind::DaCapoAlFine => Navigation::DaCapoAlFine,
        JumpKind::DaCapoAlCoda => Navigation::DaCapoAlCoda,
        JumpKind::DalSegno => Navigation::DalSegno,
        JumpKind::DalSegnoAlFine => Navigation::DalSegnoAlFine,
        JumpKind::DalSegnoAlCoda => Navigation::DalSegnoAlCoda,
        JumpKind::Fine => Navigation::Fine,
        JumpKind::ToCoda => Navigation::ToCoda,
        JumpKind::RepeatOpen | JumpKind::RepeatClose => return None,
    })
}

pub(crate) fn navigation_to_optimized(navigation: Navigation) -> JumpKind {
    match navigation {
        Navigation::Segno => JumpKind::Segno,
        Navigation::Coda => JumpKind::Coda,
        Navigation::DaCapo => JumpKind::DaCapo,
        Navigation::DaCapoAlFine => JumpKind::DaCapoAlFine,
        Navigation::DaCapoAlCoda => JumpKind::DaCapoAlCoda,
        Navigation::DalSegno => JumpKind::DalSegno,
        Navigation::DalSegnoAlFine => JumpKind::DalSegnoAlFine,
        Navigation::DalSegnoAlCoda => JumpKind::DalSegnoAlCoda,
        Navigation::Fine => JumpKind::Fine,
        Navigation::ToCoda => JumpKind::ToCoda,
    }
}

/// A transposing instrument's interval; `None` for a concert-pitch one.
pub(crate) fn transposition_to_optimized(t: Transposition) -> Option<OptTranspose> {
    (!t.is_none()).then_some(OptTranspose {
        diatonic: Some(t.diatonic as i16),
        chromatic: t.chromatic as i16,
        octave_change: None,
    })
}

/// A file without `<transposeDiatonic>` gets the nearest interval.
pub(crate) fn transposition_to_model(t: Option<&OptTranspose>) -> Transposition {
    t.map_or_else(Transposition::default, |t| match t.diatonic {
        Some(diatonic) => Transposition {
            diatonic: diatonic as i8,
            chromatic: t.chromatic as i8,
        },
        None => Transposition::from_chromatic(t.chromatic as i8),
    })
}

pub(crate) fn notehead_to_optimized(head: Notehead) -> Option<OptNotehead> {
    match head {
        Notehead::Normal => None,
        Notehead::Cross => Some(OptNotehead::X),
        Notehead::CircledCross => Some(OptNotehead::CircleX),
        Notehead::Diamond => Some(OptNotehead::Diamond),
        Notehead::Triangle => Some(OptNotehead::Triangle),
        Notehead::Square => Some(OptNotehead::Square),
        Notehead::Slash => Some(OptNotehead::Slash),
    }
}

pub(crate) fn notehead_to_model(head: Option<OptNotehead>) -> Notehead {
    match head {
        Some(OptNotehead::X) => Notehead::Cross,
        Some(OptNotehead::CircleX) => Notehead::CircledCross,
        Some(OptNotehead::Diamond) => Notehead::Diamond,
        Some(OptNotehead::Triangle) => Notehead::Triangle,
        Some(OptNotehead::Square) => Notehead::Square,
        Some(OptNotehead::Slash) => Notehead::Slash,
        _ => Notehead::Normal,
    }
}

/// A fingering, string number or open string as MuseScore prints it. A
/// finger number is written as is (a keyboard's 1-5, a guitar's 1-4), in
/// the left-hand guitar style on a `fretted` instrument; the thumb (0) as
/// a left-hand "T" there or not, since a left-hand 0 is an open string,
/// written that way.
pub(crate) fn fingering_to_optimized(
    technical: &Technical,
    fretted: bool,
) -> Option<guitarpro::model::optimized::note::Fingering> {
    use guitarpro::model::optimized::note::{Fingering, FingeringKind};
    let (text, kind) = match technical {
        Technical::Fingering(0) if fretted => ("T".to_string(), FingeringKind::LeftHand),
        Technical::Fingering(0) => ("T".to_string(), FingeringKind::Plain),
        Technical::Fingering(finger) if fretted => (finger.to_string(), FingeringKind::LeftHand),
        Technical::Fingering(finger) => (finger.to_string(), FingeringKind::Plain),
        Technical::OpenString if fretted => ("0".to_string(), FingeringKind::LeftHand),
        Technical::OpenString => ("0".to_string(), FingeringKind::Plain),
        Technical::StringNumber(string) => (string.to_string(), FingeringKind::StringNumber),
        _ => return None,
    };
    Some(Fingering { text, kind })
}

/// A MuseScore fingering as the model's mark: the inverse of
/// [`fingering_to_optimized`]. A 0 is an open string in either style (no
/// keyboard finger is 0). A right-hand finger, or a text that isn't a
/// number where one is meant, has none.
pub(crate) fn fingering_to_model(
    fingering: &guitarpro::model::optimized::note::Fingering,
) -> Option<Technical> {
    use guitarpro::model::optimized::note::FingeringKind;
    let text = fingering.text.trim();
    let number = text.parse::<u8>().ok();
    match fingering.kind {
        FingeringKind::Plain | FingeringKind::LeftHand => match text {
            "T" | "t" => Some(Technical::Fingering(0)),
            "0" => Some(Technical::OpenString),
            _ => number.map(Technical::Fingering),
        },
        FingeringKind::StringNumber => number.map(Technical::StringNumber),
        FingeringKind::RightHand => None,
    }
}

/// `guitarpro` pairs slur ends by position, so the id is only nominal.
pub(crate) fn slur_to_optimized(slur: Slur) -> Option<OptSlur> {
    let kind = match slur {
        Slur::None => return None,
        Slur::Start => OptSlurKind::Start,
        Slur::Stop => OptSlurKind::End,
        Slur::StopStart => OptSlurKind::EndStart,
    };
    Some(OptSlur { slur_id: 0, kind })
}

pub(crate) fn slur_to_model(slur: Option<OptSlur>) -> Slur {
    match slur.map(|s| s.kind) {
        Some(OptSlurKind::Start) => Slur::Start,
        Some(OptSlurKind::End) => Slur::Stop,
        Some(OptSlurKind::EndStart) => Slur::StopStart,
        None => Slur::None,
    }
}
