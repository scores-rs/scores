//! Mappings between the model's values and MEI's attribute vocabularies.

use mei_scores::data::{
    self, Accidental, BarRendition, ClefShape, HairpinForm, PitchName, Place, RepeatMarkFunc,
};
use scores_core::{
    Articulation, BarlineType, Clef, Dynamic, Mode, Navigation, NoteValue, Ornament, Step,
    Technical, Tie, Wedge,
};

pub(crate) fn note_value_to_dur(value: NoteValue) -> data::Duration {
    data::Duration::Fraction(match value {
        // MEI's mensural vocabulary has the maxima; CMN stops at the long.
        NoteValue::Maxima => return data::Duration::Other("maxima".into()),
        NoteValue::Long => return data::Duration::Long,
        NoteValue::Breve => return data::Duration::Breve,
        NoteValue::Whole => 1,
        NoteValue::Half => 2,
        NoteValue::Quarter => 4,
        NoteValue::Eighth => 8,
        NoteValue::Sixteenth => 16,
        NoteValue::ThirtySecond => 32,
        NoteValue::SixtyFourth => 64,
        NoteValue::OneHundredTwentyEighth => 128,
        NoteValue::TwoHundredFiftySixth => 256,
    })
}

/// `@dur` as a fraction of a whole note; anything else (unset, `breve`,
/// `long`) reads as a quarter, the default.
pub(crate) fn dur_fraction(dur: Option<&data::Duration>) -> u32 {
    match dur {
        Some(data::Duration::Fraction(n)) => *n,
        _ => 4,
    }
}

/// What [`dur_fraction`]/[`dur_to_note_value`] approximate: a `@dur`
/// outside whole to 256th, which reads as a quarter.
pub(crate) fn dur_loss(dur: Option<&data::Duration>) -> Option<&'static str> {
    Some(match dur? {
        data::Duration::Long => "longas, read as quarters",
        data::Duration::Breve => "breves, read as quarters",
        data::Duration::Fraction(1 | 2 | 4 | 8 | 16 | 32 | 64 | 128 | 256) => return None,
        _ => "unsupported note values, read as quarters",
    })
}

pub(crate) fn dur_to_note_value(dur: u32) -> NoteValue {
    match dur {
        1 => NoteValue::Whole,
        2 => NoteValue::Half,
        4 => NoteValue::Quarter,
        8 => NoteValue::Eighth,
        16 => NoteValue::Sixteenth,
        32 => NoteValue::ThirtySecond,
        64 => NoteValue::SixtyFourth,
        128 => NoteValue::OneHundredTwentyEighth,
        256 => NoteValue::TwoHundredFiftySixth,
        _ => NoteValue::Quarter,
    }
}

pub(crate) fn step_to_pname(step: Step) -> PitchName {
    match step {
        Step::A => PitchName::A,
        Step::B => PitchName::B,
        Step::C => PitchName::C,
        Step::D => PitchName::D,
        Step::E => PitchName::E,
        Step::F => PitchName::F,
        Step::G => PitchName::G,
    }
}

/// An unset `@pname` reads as C.
pub(crate) fn pname_to_step(pname: Option<PitchName>) -> Step {
    match pname {
        Some(PitchName::A) => Step::A,
        Some(PitchName::B) => Step::B,
        Some(PitchName::D) => Step::D,
        Some(PitchName::E) => Step::E,
        Some(PitchName::F) => Step::F,
        Some(PitchName::G) => Step::G,
        Some(PitchName::C) | None => Step::C,
    }
}

pub(crate) fn alter_to_accid_ges(alter: i8) -> Option<Accidental> {
    match alter {
        2 => Some(Accidental::DoubleSharp),
        1 => Some(Accidental::Sharp),
        -1 => Some(Accidental::Flat),
        -2 => Some(Accidental::DoubleFlat),
        _ => None,
    }
}

/// Whether [`accid_ges_to_alter`] reads `accid` as natural without it being
/// one (triple and quarter-tone accidentals, unknown values).
pub(crate) fn accid_ges_is_lost(accid: &Accidental) -> bool {
    matches!(accid, Accidental::Other(_))
}

pub(crate) fn accid_ges_to_alter(accid: &Accidental) -> i8 {
    match accid {
        Accidental::DoubleSharp => 2,
        Accidental::Sharp => 1,
        Accidental::Flat => -1,
        Accidental::DoubleFlat => -2,
        _ => 0,
    }
}

pub(crate) fn tie_to_attr(tie: Tie) -> Option<data::Tie> {
    match tie {
        Tie::None => None,
        Tie::Start => Some(data::Tie::Initial),
        Tie::Stop => Some(data::Tie::Terminal),
        Tie::StartStop => Some(data::Tie::Medial),
    }
}

pub(crate) fn attr_to_tie(value: &data::Tie) -> Tie {
    match value {
        data::Tie::Initial => Tie::Start,
        data::Tie::Terminal => Tie::Stop,
        data::Tie::Medial => Tie::StartStop,
        data::Tie::Other(_) => Tie::None,
    }
}

pub(crate) fn mode_to_attr(mode: Mode) -> data::Mode {
    match mode {
        Mode::Major => data::Mode::Major,
        Mode::Minor => data::Mode::Minor,
        // MEI has no ionian: it is major.
        Mode::Ionian => data::Mode::Major,
        Mode::Dorian => data::Mode::Dorian,
        Mode::Phrygian => data::Mode::Phrygian,
        Mode::Lydian => data::Mode::Lydian,
        Mode::Mixolydian => data::Mode::Mixolydian,
        Mode::Aeolian => data::Mode::Aeolian,
        Mode::Locrian => data::Mode::Locrian,
    }
}

/// Whether [`attr_to_mode`] reads `value` as major without it being major.
pub(crate) fn mode_is_lost(value: &data::Mode) -> bool {
    attr_to_mode(value) == Mode::Major && !value.as_str().eq_ignore_ascii_case("major")
}

/// The mode of `@mode`; anything unknown reads as major.
pub(crate) fn attr_to_mode(value: &data::Mode) -> Mode {
    match value.as_str().to_ascii_lowercase().as_str() {
        "minor" => Mode::Minor,
        "dorian" => Mode::Dorian,
        "phrygian" => Mode::Phrygian,
        "lydian" => Mode::Lydian,
        "mixolydian" => Mode::Mixolydian,
        "aeolian" => Mode::Aeolian,
        "locrian" => Mode::Locrian,
        _ => Mode::Major,
    }
}

pub(crate) fn clef_to_shape_line(clef: Clef) -> (ClefShape, i8) {
    match (clef, clef.sign_and_line()) {
        (_, Some(('G', line))) => (ClefShape::G, line as i8),
        (_, Some(('F', line))) => (ClefShape::F, line as i8),
        (_, Some((_, line))) => (ClefShape::C, line as i8),
        (Clef::Tab, None) => (ClefShape::Tab, 5),
        // MEI has no blank clef: a percussion clef draws no pitches either.
        _ => (ClefShape::Perc, 3),
    }
}

/// A clef's octave mark as MEI's `dis`/`dis.place` values.
pub(crate) fn clef_dis(clef: Clef) -> Option<(u8, Place)> {
    match clef.octave_change() {
        -2 => Some((15, Place::Below)),
        -1 => Some((8, Place::Below)),
        1 => Some((8, Place::Above)),
        2 => Some((15, Place::Above)),
        _ => None,
    }
}

/// `clef` with the octave mark of MEI's `dis`/`dis.place` values.
pub(crate) fn clef_with_dis(clef: Clef, dis: Option<u8>, place: Option<&Place>) -> Clef {
    let octaves = match (dis, place) {
        (Some(15), Some(Place::Below)) => -2,
        (Some(8), Some(Place::Below)) => -1,
        (Some(8), Some(Place::Above)) => 1,
        (Some(15), Some(Place::Above)) => 2,
        _ => 0,
    };
    Clef::with_octave_change(clef, octaves)
}

/// What [`shape_line_to_clef`] approximates: a clef read as the nearest
/// supported one. A missing line (`0`) means the shape's usual one.
pub(crate) fn clef_loss(shape: &ClefShape, line: i8) -> Option<&'static str> {
    Some(match shape.as_str() {
        "GG" => "double-G clefs, read as treble 8 below",
        "perc" | "percussion" | "TAB" => return None,
        "G" | "F" | "C" => {
            if shape_line(shape, line).is_some() {
                return None;
            }
            "sub-bass clefs and other clef lines, read as the usual line"
        }
        _ => "unsupported clefs, read as treble",
    })
}

/// The pitched clef `shape` on `line` (0: the shape's usual line).
fn shape_line(shape: &ClefShape, line: i8) -> Option<Clef> {
    let sign = shape.as_str().chars().next()?;
    let line = match (sign, line) {
        ('G', 0) => 2,
        ('F', 0) => 4,
        ('C', 0) => 3,
        (_, line) => u8::try_from(line).ok()?,
    };
    Clef::from_sign_and_line(sign, line, 0)
}

pub(crate) fn shape_line_to_clef(shape: &ClefShape, line: i8) -> Clef {
    match shape.as_str() {
        "perc" | "percussion" => Clef::Percussion,
        "TAB" => Clef::Tab,
        "GG" => Clef::TrebleOctaveDown,
        "F" => shape_line(shape, line).unwrap_or(Clef::Bass),
        "C" => shape_line(shape, line).unwrap_or(Clef::Alto),
        _ => shape_line(shape, line).unwrap_or(Clef::Treble),
    }
}

/// `<dynam>` holds its dynamic mark as text content, matching real MEI.
pub(crate) fn dynamic_to_text(dynamic: &Dynamic) -> String {
    match dynamic {
        Dynamic::P => "p".into(),
        Dynamic::Pp => "pp".into(),
        Dynamic::Ppp => "ppp".into(),
        Dynamic::Pppp => "pppp".into(),
        Dynamic::Ppppp => "ppppp".into(),
        Dynamic::Pppppp => "pppppp".into(),
        Dynamic::F => "f".into(),
        Dynamic::Ff => "ff".into(),
        Dynamic::Fff => "fff".into(),
        Dynamic::Ffff => "ffff".into(),
        Dynamic::Fffff => "fffff".into(),
        Dynamic::Ffffff => "ffffff".into(),
        Dynamic::Mp => "mp".into(),
        Dynamic::Mf => "mf".into(),
        Dynamic::Sf => "sf".into(),
        Dynamic::Sfp => "sfp".into(),
        Dynamic::Sfpp => "sfpp".into(),
        Dynamic::Fp => "fp".into(),
        Dynamic::Rf => "rf".into(),
        Dynamic::Rfz => "rfz".into(),
        Dynamic::Sfz => "sfz".into(),
        Dynamic::Sffz => "sffz".into(),
        Dynamic::Fz => "fz".into(),
        Dynamic::N => "n".into(),
        Dynamic::Pf => "pf".into(),
        Dynamic::Sfzp => "sfzp".into(),
        Dynamic::Other(s) => s.clone(),
    }
}

pub(crate) fn text_to_dynamic(text: &str) -> Dynamic {
    match text {
        "p" => Dynamic::P,
        "pp" => Dynamic::Pp,
        "ppp" => Dynamic::Ppp,
        "pppp" => Dynamic::Pppp,
        "ppppp" => Dynamic::Ppppp,
        "pppppp" => Dynamic::Pppppp,
        "f" => Dynamic::F,
        "ff" => Dynamic::Ff,
        "fff" => Dynamic::Fff,
        "ffff" => Dynamic::Ffff,
        "fffff" => Dynamic::Fffff,
        "ffffff" => Dynamic::Ffffff,
        "mp" => Dynamic::Mp,
        "mf" => Dynamic::Mf,
        "sf" => Dynamic::Sf,
        "sfp" => Dynamic::Sfp,
        "sfpp" => Dynamic::Sfpp,
        "fp" => Dynamic::Fp,
        "rf" => Dynamic::Rf,
        "rfz" => Dynamic::Rfz,
        "sfz" => Dynamic::Sfz,
        "sffz" => Dynamic::Sffz,
        "fz" => Dynamic::Fz,
        "n" => Dynamic::N,
        "pf" => Dynamic::Pf,
        "sfzp" => Dynamic::Sfzp,
        other => Dynamic::Other(other.to_string()),
    }
}

/// Real MEI's `<hairpin>` has no "stop" form of its own (a hairpin spans a
/// range via `@tstamp2`/`@endid`); `"end"` is this plugin's own extension so
/// a [`Wedge::Stop`] has something to round-trip through.
pub(crate) fn wedge_to_form(wedge: Wedge) -> HairpinForm {
    match wedge {
        Wedge::CrescendoStart => HairpinForm::Cres,
        Wedge::DiminuendoStart => HairpinForm::Dim,
        Wedge::Stop => HairpinForm::Other("end".into()),
    }
}

pub(crate) fn form_to_wedge(form: &HairpinForm) -> Option<Wedge> {
    match form.as_str() {
        "cres" => Some(Wedge::CrescendoStart),
        "dim" => Some(Wedge::DiminuendoStart),
        "end" => Some(Wedge::Stop),
        _ => None,
    }
}

/// Written as an `<artic artic="...">` child of `<note>` (valid real MEI),
/// using `data.ARTICULATION` values where MEI has one. Breath marks and
/// caesuras are separate control events in real MEI (`<breath>`/
/// `<caesura>`), so `"breath"`/`"caes"` are this plugin's own codes.
pub(crate) fn articulation_to_code(articulation: &Articulation) -> String {
    match articulation {
        Articulation::Accent => "acc".into(),
        Articulation::StrongAccent => "marc".into(),
        Articulation::Staccato => "stacc".into(),
        Articulation::Tenuto => "ten".into(),
        Articulation::DetachedLegato => "ten-stacc".into(),
        Articulation::Staccatissimo => "stacciss".into(),
        Articulation::Spiccato => "spicc".into(),
        Articulation::Scoop => "scoop".into(),
        Articulation::Plop => "plop".into(),
        Articulation::Doit => "doit".into(),
        Articulation::Falloff => "fall".into(),
        Articulation::BreathMark => "breath".into(),
        Articulation::Caesura => "caes".into(),
        Articulation::Stress => "stress".into(),
        Articulation::Unstress => "unstress".into(),
        Articulation::SoftAccent => "acc-soft".into(),
        Articulation::Other(s) => s.clone(),
    }
}

pub(crate) fn code_to_articulation(code: &str) -> Articulation {
    match code {
        "acc" => Articulation::Accent,
        "marc" => Articulation::StrongAccent,
        "stacc" => Articulation::Staccato,
        "ten" => Articulation::Tenuto,
        // "detls"/"soft-acc" are what older versions of this plugin wrote.
        "ten-stacc" | "detls" => Articulation::DetachedLegato,
        "stacciss" => Articulation::Staccatissimo,
        "spicc" => Articulation::Spiccato,
        "scoop" => Articulation::Scoop,
        "plop" => Articulation::Plop,
        "doit" => Articulation::Doit,
        "fall" => Articulation::Falloff,
        "breath" => Articulation::BreathMark,
        "caes" => Articulation::Caesura,
        "stress" => Articulation::Stress,
        "unstress" => Articulation::Unstress,
        "acc-soft" | "soft-acc" => Articulation::SoftAccent,
        other => Articulation::Other(other.to_string()),
    }
}

/// The technical marks MEI's `data.ARTICULATION` has a value for
/// (bowings, harmonics, open and stopped strings), written as `<artic>`
/// like the articulations. Fingerings and string numbers are `<fing>` and
/// `<stringNum>`-style elements `mei_scores` doesn't model.
pub(crate) fn technical_to_code(technical: &Technical) -> Option<&'static str> {
    Some(match technical {
        Technical::UpBow => "upbow",
        Technical::DownBow => "dnbow",
        Technical::Harmonic => "harm",
        Technical::OpenString => "open",
        Technical::Stopped => "stop",
        Technical::Fingering(_) | Technical::StringNumber(_) | Technical::Other(_) => {
            return None;
        }
    })
}

pub(crate) fn code_to_technical(code: &str) -> Option<Technical> {
    Some(match code {
        "upbow" => Technical::UpBow,
        "dnbow" => Technical::DownBow,
        "harm" => Technical::Harmonic,
        "open" => Technical::OpenString,
        "stop" => Technical::Stopped,
        _ => return None,
    })
}

/// Ornaments each map to a distinct MEI-ish child element of `<note>`.
/// `<trill>`, `<mordent form="lower|upper">` and `<turn form="lower|upper">`
/// are close to real MEI usage; everything else round-trips through this
/// plugin's own generic `<ornam type="...">` (with `count` for tremolo).
pub(crate) enum OrnamentElement {
    Trill,
    Mordent { upper: bool },
    Turn { upper: bool },
    Generic { kind: String, count: Option<u8> },
}

pub(crate) fn ornament_to_element(ornament: &Ornament) -> OrnamentElement {
    match ornament {
        Ornament::TrillMark => OrnamentElement::Trill,
        Ornament::Mordent => OrnamentElement::Mordent { upper: false },
        Ornament::InvertedMordent => OrnamentElement::Mordent { upper: true },
        Ornament::Turn => OrnamentElement::Turn { upper: true },
        Ornament::InvertedTurn => OrnamentElement::Turn { upper: false },
        Ornament::DelayedTurn => OrnamentElement::Generic {
            kind: "delayed-turn".into(),
            count: None,
        },
        Ornament::DelayedInvertedTurn => OrnamentElement::Generic {
            kind: "delayed-inverted-turn".into(),
            count: None,
        },
        Ornament::VerticalTurn => OrnamentElement::Generic {
            kind: "vertical-turn".into(),
            count: None,
        },
        Ornament::InvertedVerticalTurn => OrnamentElement::Generic {
            kind: "inverted-vertical-turn".into(),
            count: None,
        },
        Ornament::Shake => OrnamentElement::Generic {
            kind: "shake".into(),
            count: None,
        },
        Ornament::WavyLine => OrnamentElement::Generic {
            kind: "wavy-line".into(),
            count: None,
        },
        Ornament::Schleifer => OrnamentElement::Generic {
            kind: "schleifer".into(),
            count: None,
        },
        Ornament::Tremolo(n) => OrnamentElement::Generic {
            kind: "tremolo".into(),
            count: Some(*n),
        },
        // Real MEI's `<fTrem>` container isn't modeled by `mei_scores`.
        Ornament::TremoloPair(n) => OrnamentElement::Generic {
            kind: "tremolo-pair".into(),
            count: Some(*n),
        },
        Ornament::Haydn => OrnamentElement::Generic {
            kind: "haydn".into(),
            count: None,
        },
        Ornament::Other(s) => OrnamentElement::Generic {
            kind: s.clone(),
            count: None,
        },
    }
}

pub(crate) fn generic_kind_to_ornament(kind: &str, count: Option<u8>) -> Ornament {
    match kind {
        "delayed-turn" => Ornament::DelayedTurn,
        "delayed-inverted-turn" => Ornament::DelayedInvertedTurn,
        "vertical-turn" => Ornament::VerticalTurn,
        "inverted-vertical-turn" => Ornament::InvertedVerticalTurn,
        "shake" => Ornament::Shake,
        "wavy-line" => Ornament::WavyLine,
        "schleifer" => Ornament::Schleifer,
        "tremolo" => Ornament::Tremolo(count.unwrap_or(1)),
        "tremolo-pair" => Ornament::TremoloPair(count.unwrap_or(1)),
        "haydn" => Ornament::Haydn,
        other => Ornament::Other(other.to_string()),
    }
}

/// The barline style at `@right` (real MEI `data.BARRENDITION` values);
/// `repeat_end`/`repeat_start` are encoded separately (see `write.rs`), so
/// this only ever needs to express the plain visual styles. MEI has no
/// heavy-light, tick or short barline, so those three use this plugin's own
/// values.
pub(crate) fn barline_type_to_rend(kind: BarlineType) -> Option<BarRendition> {
    Some(match kind {
        BarlineType::Regular => return None,
        BarlineType::Dotted => BarRendition::Dotted,
        BarlineType::Dashed => BarRendition::Dashed,
        BarlineType::Heavy => BarRendition::Heavy,
        BarlineType::LightLight => BarRendition::Dbl,
        BarlineType::LightHeavy => BarRendition::End,
        BarlineType::HeavyLight => BarRendition::Other("heavyLight".into()),
        BarlineType::HeavyHeavy => BarRendition::DblHeavy,
        BarlineType::LightHeavyLight => BarRendition::Other("lightHeavyLight".into()),
        BarlineType::Tick => BarRendition::Other("tick".into()),
        BarlineType::Short => BarRendition::Other("short".into()),
        BarlineType::NoBarline => BarRendition::Invis,
    })
}

/// Also accepts the MusicXML-style names (`lightLight`, ...) that older
/// versions of this plugin wrote.
pub(crate) fn rend_to_barline_type(rend: &BarRendition) -> BarlineType {
    match rend.as_str() {
        "dotted" | "dbldotted" => BarlineType::Dotted,
        "dashed" | "dbldashed" => BarlineType::Dashed,
        "heavy" => BarlineType::Heavy,
        "dbl" | "lightLight" => BarlineType::LightLight,
        "end" | "lightHeavy" => BarlineType::LightHeavy,
        "heavyLight" => BarlineType::HeavyLight,
        "lightHeavyLight" => BarlineType::LightHeavyLight,
        "dblheavy" | "heavyHeavy" => BarlineType::HeavyHeavy,
        "tick" => BarlineType::Tick,
        "short" => BarlineType::Short,
        "invis" => BarlineType::NoBarline,
        _ => BarlineType::Regular,
    }
}

/// D.C./D.S./Coda/Segno/Fine are written as MEI 5's `<repeatMark
/// func="...">` (a control event after the staves): `func` gives the kind of
/// mark and the text content distinguishes e.g. "D.C." from "D.C. al Fine".
/// Returns `(func, text)`; segno/coda signs carry no text.
pub(crate) fn navigation_to_repeat_mark(navigation: Navigation) -> (RepeatMarkFunc, &'static str) {
    match navigation {
        Navigation::Segno => (RepeatMarkFunc::Segno, ""),
        Navigation::Coda => (RepeatMarkFunc::Coda, ""),
        Navigation::ToCoda => (RepeatMarkFunc::Coda, "To Coda"),
        Navigation::DaCapo => (RepeatMarkFunc::DaCapo, "D.C."),
        Navigation::DaCapoAlFine => (RepeatMarkFunc::DaCapo, "D.C. al Fine"),
        Navigation::DaCapoAlCoda => (RepeatMarkFunc::DaCapo, "D.C. al Coda"),
        Navigation::DalSegno => (RepeatMarkFunc::DalSegno, "D.S."),
        Navigation::DalSegnoAlFine => (RepeatMarkFunc::DalSegno, "D.S. al Fine"),
        Navigation::DalSegnoAlCoda => (RepeatMarkFunc::DalSegno, "D.S. al Coda"),
        Navigation::Fine => (RepeatMarkFunc::Fine, "Fine"),
    }
}

/// Whether a navigation mark belongs at the end of its measure (jumps and
/// "Fine") rather than the start (segno/coda signs) - decides its `@tstamp`.
pub(crate) fn navigation_at_measure_end(navigation: Navigation) -> bool {
    !matches!(navigation, Navigation::Segno | Navigation::Coda)
}

/// Reads a `<repeatMark>` (from its `@func`, refined by its text), or - with
/// `func: None` - classifies free text such as a `<dir>`'s. Unrecognized
/// text yields `None`, so arbitrary directions aren't misread as jumps.
pub(crate) fn repeat_mark_to_navigation(
    func: Option<&RepeatMarkFunc>,
    text: &str,
) -> Option<Navigation> {
    let func = func.map(RepeatMarkFunc::as_str);
    let lower = text.trim().to_lowercase();
    let al_fine = lower.contains("fine");
    let al_coda = lower.contains("coda");
    let da_capo = || {
        Some(if al_fine {
            Navigation::DaCapoAlFine
        } else if al_coda {
            Navigation::DaCapoAlCoda
        } else {
            Navigation::DaCapo
        })
    };
    let dal_segno = || {
        Some(if al_fine {
            Navigation::DalSegnoAlFine
        } else if al_coda {
            Navigation::DalSegnoAlCoda
        } else {
            Navigation::DalSegno
        })
    };
    match func {
        Some("segno") => Some(Navigation::Segno),
        Some("coda") if lower.starts_with("to") => Some(Navigation::ToCoda),
        Some("coda") => Some(Navigation::Coda),
        Some("daCapo") => da_capo(),
        Some("dalSegno") => dal_segno(),
        Some("fine") => Some(Navigation::Fine),
        _ => {
            if lower.starts_with("d.c.") || lower.starts_with("da capo") {
                da_capo()
            } else if lower.starts_with("d.s.") || lower.starts_with("dal segno") {
                dal_segno()
            } else {
                match lower.as_str() {
                    "fine" => Some(Navigation::Fine),
                    "to coda" => Some(Navigation::ToCoda),
                    "coda" | "\u{1d10c}" => Some(Navigation::Coda),
                    "segno" | "\u{1d10b}" => Some(Navigation::Segno),
                    _ => None,
                }
            }
        }
    }
}

/// Older versions of this plugin wrote an invented `<navigation type="...">`
/// element instead of `<repeatMark>`; still accepted on read.
pub(crate) fn type_to_navigation(value: &str) -> Option<Navigation> {
    Some(match value {
        "segno" => Navigation::Segno,
        "coda" => Navigation::Coda,
        "da-capo" => Navigation::DaCapo,
        "da-capo-al-fine" => Navigation::DaCapoAlFine,
        "da-capo-al-coda" => Navigation::DaCapoAlCoda,
        "dal-segno" => Navigation::DalSegno,
        "dal-segno-al-fine" => Navigation::DalSegnoAlFine,
        "dal-segno-al-coda" => Navigation::DalSegnoAlCoda,
        "fine" => Navigation::Fine,
        "to-coda" => Navigation::ToCoda,
        _ => return None,
    })
}
