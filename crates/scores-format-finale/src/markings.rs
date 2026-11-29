//! Recognizing articulations and dynamics from the music-font characters
//! Finale draws them with.
//!
//! Finale stores markings as glyphs, not semantics: an articulation is a
//! character in some font, a dynamic a text expression (usually music-font
//! characters). What a character means depends on the font: SMuFL fonts
//! (Finale 27's default "Finale Maestro", Bravura, ...) use SMuFL
//! codepoints; the legacy "Maestro" font has its own 8-bit layout. The
//! tables follow `denigma`'s classification and the `smufl-mapping`
//! project's Maestro table (both MIT).

use scores_core::{
    Arpeggio, Articulation, Dynamic, Navigation, Ornament, SpanEdge, Technical, Tempo,
};

/// How a font's characters are interpreted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontKind {
    Smufl,
    /// The legacy Maestro music font.
    Maestro,
    /// A text font, or a music font the reader has no table for.
    Other,
}

/// Families that use SMuFL codepoints (musxdom's list), compared
/// lowercased without whitespace.
const SMUFL_FONTS: &[&str] = &[
    "bravura",
    "bravuratext",
    "chaconneex",
    "emmentaler",
    "emmentalertext",
    "finaleash",
    "finaleashtext",
    "finalebroadway",
    "finalebroadwaylegacytext",
    "finalebroadwaytext",
    "finaleengraver",
    "finalejazz",
    "finalejazztext",
    "finalejazztextlowercase",
    "finalelegacy",
    "finalemaestro",
    "finalemaestrotext",
    "gonville",
    "gonvilletext",
    "leland",
    "lelandtext",
    "musejazz",
    "musejazztext",
    "petaluma",
    "petalumascript",
    "petalumatext",
    "sebastian",
    "sebastiantext",
];

pub fn font_kind(name: &str) -> FontKind {
    let normalized: String = name
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    if SMUFL_FONTS.contains(&normalized.as_str()) {
        FontKind::Smufl
    } else if normalized == "maestro" || normalized == "maestrowide" {
        FontKind::Maestro
    } else {
        FontKind::Other
    }
}

/// What an articulation symbol means for a note.
#[derive(Debug, Clone, PartialEq)]
pub enum Mark {
    Articulation(Articulation),
    Ornament(Ornament),
    Fermata,
    Technical(Technical),
    Arpeggio(Arpeggio),
    /// A pedal sign: "Ped." (start) or a release (stop).
    Pedal(SpanEdge),
}

/// What a "copy" articulation (one Finale stretches over a chord or along
/// notes) draws: an arpeggio or a trill extension, by its character.
pub fn copy_mark(character: u32, font: FontKind) -> Option<CopyMark> {
    Some(match (font, character) {
        (FontKind::Smufl, 0xE634 | 0xEAA9 | 0xEAAA) | (FontKind::Maestro, 103) => {
            CopyMark::Arpeggio(Arpeggio::Plain)
        }
        (FontKind::Smufl, 0xE635 | 0xEAAD) => CopyMark::Arpeggio(Arpeggio::Up),
        (FontKind::Smufl, 0xE636 | 0xEAAE) => CopyMark::Arpeggio(Arpeggio::Down),
        (FontKind::Smufl, 0xEAA4) | (FontKind::Maestro, 126) => CopyMark::TrillExtension,
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyMark {
    Arpeggio(Arpeggio),
    TrillExtension,
}

/// The marks an articulation character stands for (combined symbols such
/// as accent-staccato give two); empty if it isn't recognized.
pub fn articulation_marks(character: u32, font: FontKind) -> Vec<Mark> {
    use Articulation as A;
    use Mark::{Articulation as Art, Ornament as Orn};
    match font {
        FontKind::Smufl => match character {
            0xE4A0 | 0xE4A1 | 0x1D17B => vec![Art(A::Accent)],
            0xE4AC | 0xE4AD | 0x1D17F => vec![Art(A::StrongAccent)],
            0xE4A2 | 0xE4A3 | 0x1D17C => vec![Art(A::Staccato)],
            0xE4A6 | 0xE4A7 => vec![Art(A::Spiccato)],
            0xE4A8..=0xE4AB | 0x1D17E => vec![Art(A::Staccatissimo)],
            0xE4A4 | 0xE4A5 | 0x1D17D => vec![Art(A::Tenuto)],
            0xE4B2 | 0xE4B3 => vec![Art(A::DetachedLegato)],
            0xE4B0 | 0xE4B1 => vec![Art(A::Accent), Art(A::Staccato)],
            0xE4B4 | 0xE4B5 => vec![Art(A::Accent), Art(A::Tenuto)],
            0xE4AE | 0xE4AF => vec![Art(A::StrongAccent), Art(A::Staccato)],
            0xE4BC | 0xE4BD => vec![Art(A::StrongAccent), Art(A::Tenuto)],
            0xE4B6 | 0xE4B7 => vec![Art(A::Stress)],
            0xE4B8 | 0xE4B9 => vec![Art(A::Unstress)],
            0xED40 | 0xED41 => vec![Art(A::SoftAccent)],
            0xE4C0..=0xE4C9 => vec![Mark::Fermata],
            0xE610 | 0xE611 => vec![Mark::Technical(Technical::DownBow)],
            0xE612 | 0xE613 => vec![Mark::Technical(Technical::UpBow)],
            0xE614 => vec![Mark::Technical(Technical::Harmonic)],
            0xE5E5 => vec![Mark::Technical(Technical::Stopped)],
            0xE5E7 => vec![Mark::Technical(Technical::OpenString)],
            0xE880..=0xE889 => vec![Mark::Technical(Technical::Fingering(
                (character - 0xE880) as u8,
            ))],
            0xE650 | 0xE651 => vec![Mark::Pedal(SpanEdge::Start)],
            0xE655 => vec![Mark::Pedal(SpanEdge::Stop)],
            0xE4CE..=0xE4D0 | 0xE4D5 => vec![Art(A::BreathMark)],
            0xE4D1..=0xE4D4 => vec![Art(A::Caesura)],
            0xE5D0 => vec![Art(A::Scoop)],
            0xE5E0 => vec![Art(A::Plop)],
            0xE5D4..=0xE5D6 => vec![Art(A::Doit)],
            0xE5D7..=0xE5DF => vec![Art(A::Falloff)],
            0xE566 | 0xE56E | 0xF5B2..=0xF5B4 => vec![Orn(Ornament::TrillMark)],
            0xE567 => vec![Orn(Ornament::Turn)],
            0xE568 | 0xE569 => vec![Orn(Ornament::InvertedTurn)],
            0xE56A => vec![Orn(Ornament::VerticalTurn)],
            0xE56B => vec![Orn(Ornament::InvertedVerticalTurn)],
            0xE587 => vec![Orn(Ornament::Schleifer)],
            0xE56D => vec![Orn(Ornament::Mordent)],
            0xE56C => vec![Orn(Ornament::InvertedMordent)],
            0xE56F => vec![Orn(Ornament::Haydn)],
            0xE220..=0xE224 => vec![Orn(Ornament::Tremolo((character - 0xE220 + 1) as u8))],
            0x1D167..=0x1D169 => vec![Orn(Ornament::Tremolo((character - 0x1D167 + 1) as u8))],
            0x1D16A..=0x1D16C => vec![Orn(Ornament::Tremolo((character - 0x1D16A + 1) as u8))],
            _ => Vec::new(),
        },
        FontKind::Maestro => match character {
            62 => vec![Art(A::Accent)],
            94 | 118 => vec![Art(A::StrongAccent)],
            46 => vec![Art(A::Staccato)],
            174 | 39 => vec![Art(A::Spiccato)],
            171 | 216 => vec![Art(A::Staccatissimo)],
            45 => vec![Art(A::Tenuto)],
            248 | 60 => vec![Art(A::DetachedLegato)],
            249 | 223 => vec![Art(A::Accent), Art(A::Staccato)],
            138 | 137 => vec![Art(A::Accent), Art(A::Tenuto)],
            172 | 232 => vec![Art(A::StrongAccent), Art(A::Staccato)],
            71 => vec![Art(A::Stress)],
            85 | 117 => vec![Mark::Fermata],
            44 | 133 => vec![Art(A::BreathMark)],
            34 => vec![Art(A::Caesura)],
            217 | 181 => vec![Orn(Ornament::TrillMark)],
            84 => vec![Orn(Ornament::Turn)],
            77 => vec![Orn(Ornament::Mordent)],
            109 => vec![Orn(Ornament::InvertedMordent)],
            33 => vec![Orn(Ornament::Tremolo(1))],
            64 => vec![Orn(Ornament::Tremolo(2))],
            190 => vec![Orn(Ornament::Tremolo(3))],
            _ => Vec::new(),
        },
        FontKind::Other => Vec::new(),
    }
}

/// The letters a dynamic glyph spells (`ff` for SMuFL's dynamicFF).
fn dynamic_letters(character: u32, font: FontKind) -> Option<&'static str> {
    match font {
        FontKind::Smufl => Some(match character {
            0xE520 => "p",
            0xE521 => "m",
            0xE522 => "f",
            0xE523 => "r",
            0xE524 => "s",
            0xE525 => "z",
            0xE526 | 0xE541 => "n",
            0xE527 => "pppppp",
            0xE528 => "ppppp",
            0xE529 => "pppp",
            0xE52A => "ppp",
            0xE52B => "pp",
            0xE52C => "mp",
            0xE52D => "mf",
            0xE52E => "pf",
            0xE52F => "ff",
            0xE530 => "fff",
            0xE531 => "ffff",
            0xE532 => "fffff",
            0xE533 => "ffffff",
            0xE534 => "fp",
            0xE535 => "fz",
            0xE536 => "sf",
            0xE537 => "sfp",
            0xE538 => "sfpp",
            0xE539 => "sfz",
            0xE53A => "sfzp",
            0xE53B => "sffz",
            0xE53C => "rf",
            0xE53D => "rfz",
            _ => return None,
        }),
        FontKind::Maestro => Some(match maestro_byte(character)? {
            112 => "p",
            189 => "m",
            102 => "f",
            142 => "r",
            115 => "s",
            122 => "z",
            150 => "n",
            175 => "pppp",
            184 => "ppp",
            185 => "pp",
            80 => "mp",
            70 => "mf",
            196 => "ff",
            236 => "fff",
            235 => "ffff",
            234 => "fp",
            90 => "fz",
            83 => "sf",
            130 => "sfp",
            182 => "sfpp",
            167 => "sfz",
            141 => "sffz",
            _ => return None,
        }),
        FontKind::Other => None,
    }
}

/// MacRoman's upper half, 0x80 to 0xFF.
const MAC_ROMAN: &str = "ÄÅÇÉÑÖÜáàâäãåçéèêëíìîïñóòôöõúùûü†°¢£§•¶ß®©™´¨≠ÆØ∞±≤≥¥µ∂∑∏π∫ªºΩæø\
¿¡¬√ƒ≈∆«»…\u{a0}ÀÃÕŒœ–—“”‘’÷◊ÿŸ⁄€‹›ﬁﬂ‡·‚„‰ÂÊÁËÈÍÎÏÌÓÔ\u{f8ff}ÒÚÛÙıˆ˜¯˘˙˚¸˝˛ˇ";

fn mac_roman_byte(c: char) -> Option<u8> {
    MAC_ROMAN
        .chars()
        .position(|m| m == c)
        .map(|i| 0x80 + i as u8)
}

/// A Maestro character's byte: stored either as a Latin-1 codepoint or, in
/// files from Macs, as its MacRoman reading (pp, byte 185, as U+03C0 'π').
fn maestro_byte(character: u32) -> Option<u8> {
    if character <= 0xFF {
        Some(character as u8)
    } else {
        mac_roman_byte(char::from_u32(character)?)
    }
}

/// A note glyph's length in quarters, for metronome marks.
fn note_quarters(c: char, font: FontKind) -> Option<f64> {
    let unicode = match c {
        '\u{1D15D}' => Some(4.0),
        '\u{1D15E}' => Some(2.0),
        '\u{2669}' | '\u{1D15F}' => Some(1.0),
        '\u{266A}' | '\u{1D160}' => Some(0.5),
        '\u{1D161}' => Some(0.25),
        _ => None,
    };
    unicode.or(match font {
        FontKind::Smufl => match c as u32 {
            0xECA0 | 0xE1D0 | 0xE1D1 => Some(8.0),
            0xECA2 | 0xE1D2 => Some(4.0),
            0xECA3 | 0xECA4 | 0xE1D3 | 0xE1D4 => Some(2.0),
            0xECA5 | 0xECA6 | 0xE1D5 | 0xE1D6 => Some(1.0),
            0xECA7 | 0xECA8 | 0xE1D7 | 0xE1D8 => Some(0.5),
            0xECA9 | 0xECAA | 0xE1D9 | 0xE1DA => Some(0.25),
            _ => None,
        },
        FontKind::Maestro => match maestro_byte(c as u32)? {
            b'w' => Some(4.0),
            b'h' => Some(2.0),
            b'q' => Some(1.0),
            b'e' => Some(0.5),
            b'x' => Some(0.25),
            _ => None,
        },
        FontKind::Other => None,
    })
}

fn is_dot(c: char, font: FontKind) -> bool {
    c == '.' || (font == FontKind::Smufl && matches!(c as u32, 0xE1E7 | 0xECB7))
}

/// A recognized metronome mark, and whether the text holds more than it
/// (words such as "Allegro", which the model has no place for).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TempoMark {
    pub tempo: Tempo,
    pub has_words: bool,
}

/// The metronome mark in an expression's text ("♩ = 120", "Allegro (q. =
/// c. 60)"), as quarter notes per minute. A note glyph, its dots, `=`, an
/// optional "c."/"ca."/"circa" and a number; of a range ("120-132") the
/// first. Metric modulations (a note on both sides) aren't tempos.
pub fn tempo(runs: &[TextRun]) -> Option<TempoMark> {
    let chars: Vec<(char, FontKind)> = runs
        .iter()
        .flat_map(|r| r.text.chars().map(move |c| (c, r.font)))
        .collect();
    let text: Vec<char> = chars.iter().map(|(c, _)| c.to_ascii_lowercase()).collect();
    let skip_spaces = |mut i: usize| {
        while i < text.len() && text[i].is_whitespace() {
            i += 1;
        }
        i
    };
    let has_words = |range: &[char]| range.iter().any(|c| c.is_alphanumeric());
    for start in 0..chars.len() {
        let Some(mut quarters) = note_quarters(chars[start].0, chars[start].1) else {
            continue;
        };
        let mut i = start + 1;
        let mut dot = quarters / 2.0;
        while i < chars.len() && is_dot(chars[i].0, chars[i].1) {
            quarters += dot;
            dot /= 2.0;
            i += 1;
        }
        i = skip_spaces(i);
        if text.get(i) != Some(&'=') {
            continue;
        }
        i = skip_spaces(i + 1);
        for prefix in ["circa", "ca.", "c.", "ca", "~"] {
            let p: Vec<char> = prefix.chars().collect();
            if text[i..].starts_with(&p) {
                i = skip_spaces(i + p.len());
                break;
            }
        }
        let digits_end = (i..text.len())
            .find(|&j| !text[j].is_ascii_digit())
            .unwrap_or(text.len());
        let Ok(value) = text[i..digits_end]
            .iter()
            .collect::<String>()
            .parse::<f64>()
        else {
            continue;
        };
        if value <= 0.0 {
            continue;
        }
        // A range's upper end ("120-132") belongs to the mark.
        let mut end = digits_end;
        if matches!(text.get(end), Some('-' | '\u{2013}')) {
            end = (end + 1..text.len())
                .find(|&j| !text[j].is_ascii_digit())
                .unwrap_or(text.len());
        }
        return Some(TempoMark {
            tempo: Tempo {
                bpm: (value * quarters) as f32,
            },
            has_words: has_words(&text[..start]) || has_words(&text[end..]),
        });
    }
    None
}

/// What a navigation glyph is: SMuFL's segno and codas, or Maestro's.
fn navigation_glyph(c: char, font: FontKind) -> Option<Navigation> {
    match font {
        FontKind::Smufl => match c as u32 {
            0xE047 => Some(Navigation::Segno),
            0xE048 | 0xE049 => Some(Navigation::Coda),
            _ => None,
        },
        FontKind::Maestro => match maestro_byte(c as u32)? {
            37 => Some(Navigation::Segno),
            222 => Some(Navigation::Coda),
            _ => None,
        },
        FontKind::Other => match c {
            '\u{1D10B}' => Some(Navigation::Segno),
            '\u{1D10C}' => Some(Navigation::Coda),
            _ => None,
        },
    }
}

/// The navigation mark an expression is: a segno or coda glyph on its
/// own, or text such as "D.S. al Coda", "Fine" or "To Coda" (a coda glyph
/// after it, "To ⊕", counts as the word). Only the whole text counts, so
/// "Fine del primo tempo" isn't one.
pub fn navigation(runs: &[TextRun]) -> Option<Navigation> {
    let mut words = String::new();
    let mut named = String::new();
    let mut glyphs = Vec::new();
    for run in runs {
        for c in run.text.chars() {
            match navigation_glyph(c, run.font) {
                Some(nav) => {
                    glyphs.push(nav);
                    named.push_str(match nav {
                        Navigation::Segno => " segno ",
                        _ => " coda ",
                    });
                }
                None => {
                    words.push(c);
                    named.push(c);
                }
            }
        }
    }
    if words.trim().is_empty() {
        return match glyphs.as_slice() {
            [nav] => Some(*nav),
            _ => None,
        };
    }
    navigation_from_text(&words).or_else(|| navigation_from_text(&named))
}

/// The navigation mark a text spells, ignoring case and spacing ("D.C. al
/// Fine", "Da Capo", "dal segno al coda", "To Coda").
fn navigation_from_text(text: &str) -> Option<Navigation> {
    let normalized = text
        .to_lowercase()
        .replace("da capo", "d.c.")
        .replace("dal segno", "d.s.");
    let t: String = normalized.chars().filter(|c| !c.is_whitespace()).collect();
    Some(match t.as_str() {
        "segno" => Navigation::Segno,
        "coda" => Navigation::Coda,
        "d.c." | "dc" => Navigation::DaCapo,
        "d.c.alfine" | "dcalfine" => Navigation::DaCapoAlFine,
        "d.c.alcoda" | "dcalcoda" => Navigation::DaCapoAlCoda,
        "d.s." | "ds" => Navigation::DalSegno,
        "d.s.alfine" | "dsalfine" => Navigation::DalSegnoAlFine,
        "d.s.alcoda" | "dsalcoda" => Navigation::DalSegnoAlCoda,
        "fine" => Navigation::Fine,
        "tocoda" | "tocodacoda" => Navigation::ToCoda,
        _ => return None,
    })
}

/// One run of an expression's text, in the font it is drawn with.
pub struct TextRun {
    pub font: FontKind,
    pub text: String,
}

/// The dynamic an expression's text spells, if it is one. Music-font
/// glyphs count anywhere in the text ("subito p"); plain words only when
/// they are the whole text ("forte"), so "poco f" in a text font or
/// "dolce" filed under dynamics aren't dynamics.
pub fn dynamic(runs: &[TextRun]) -> Option<Dynamic> {
    let mut glyph_tokens = Vec::new();
    let mut current = String::new();
    let mut whole = String::new();
    for run in runs {
        for c in run.text.chars() {
            match dynamic_letters(c as u32, run.font) {
                Some(letters) => {
                    current.push_str(letters);
                    whole.push_str(letters);
                }
                None => {
                    if !current.is_empty() {
                        glyph_tokens.push(std::mem::take(&mut current));
                    }
                    whole.push(c);
                }
            }
        }
    }
    if !current.is_empty() {
        glyph_tokens.push(current);
    }
    let whole = whole
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    dynamic_word(&whole).or_else(|| glyph_tokens.iter().find_map(|t| dynamic_token(t)))
}

/// A dynamic letter combination (`mf`, `sfz`).
fn dynamic_token(token: &str) -> Option<Dynamic> {
    use Dynamic as D;
    Some(match token {
        "p" => D::P,
        "pp" => D::Pp,
        "ppp" => D::Ppp,
        "pppp" => D::Pppp,
        "ppppp" => D::Ppppp,
        "pppppp" => D::Pppppp,
        "f" => D::F,
        "ff" => D::Ff,
        "fff" => D::Fff,
        "ffff" => D::Ffff,
        "fffff" => D::Fffff,
        "ffffff" => D::Ffffff,
        "mp" => D::Mp,
        "mf" => D::Mf,
        "sf" => D::Sf,
        "sfp" => D::Sfp,
        "sfpp" => D::Sfpp,
        "fp" => D::Fp,
        "rf" => D::Rf,
        "rfz" => D::Rfz,
        "sfz" => D::Sfz,
        "sffz" => D::Sffz,
        "fz" => D::Fz,
        "n" => D::N,
        "pf" => D::Pf,
        "sfzp" => D::Sfzp,
        "ffp" | "ffz" => D::Other(token.to_string()),
        _ => return None,
    })
}

/// A whole expression's text as a dynamic: a letter combination or one of
/// the spelled-out forms.
fn dynamic_word(text: &str) -> Option<Dynamic> {
    use Dynamic as D;
    dynamic_token(text).or(Some(match text {
        "piano" => D::P,
        "pianissimo" => D::Pp,
        "pianississimo" => D::Ppp,
        "mezzo piano" | "mezzopiano" => D::Mp,
        "mezzo forte" | "mezzoforte" => D::Mf,
        "forte" => D::F,
        "fortissimo" => D::Ff,
        "fortississimo" => D::Fff,
        "forte piano" | "fortepiano" => D::Fp,
        "forzando" => D::Fz,
        "sforzando" | "sforzato" | "sforzado" => D::Sfz,
        "rinf" | "rinf." | "rinforzando" => D::Rf,
        "niente" => D::N,
        _ => return None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(font: FontKind, text: &str) -> TextRun {
        TextRun {
            font,
            text: text.to_string(),
        }
    }

    #[test]
    fn mac_roman_table_covers_the_upper_half() {
        assert_eq!(MAC_ROMAN.chars().count(), 128);
        assert_eq!(mac_roman_byte('π'), Some(0xB9));
    }

    #[test]
    fn classifies_fonts() {
        assert_eq!(font_kind("Finale Maestro"), FontKind::Smufl);
        assert_eq!(font_kind("Bravura"), FontKind::Smufl);
        assert_eq!(font_kind("Maestro"), FontKind::Maestro);
        assert_eq!(font_kind("Times New Roman"), FontKind::Other);
    }

    #[test]
    fn recognizes_articulations_per_font() {
        let staccato = vec![Mark::Articulation(Articulation::Staccato)];
        assert_eq!(articulation_marks(0xE4A3, FontKind::Smufl), staccato);
        assert_eq!(articulation_marks(46, FontKind::Maestro), staccato);
        assert_eq!(articulation_marks(46, FontKind::Smufl), Vec::new());
        assert_eq!(
            articulation_marks(85, FontKind::Maestro),
            vec![Mark::Fermata]
        );
        assert_eq!(
            articulation_marks(0xE222, FontKind::Smufl),
            vec![Mark::Ornament(Ornament::Tremolo(3))]
        );
    }

    #[test]
    fn recognizes_turns_and_schleifer() {
        let orn = |o| vec![Mark::Ornament(o)];
        assert_eq!(
            articulation_marks(0xE56A, FontKind::Smufl),
            orn(Ornament::VerticalTurn)
        );
        assert_eq!(
            articulation_marks(0xE56B, FontKind::Smufl),
            orn(Ornament::InvertedVerticalTurn)
        );
        assert_eq!(
            articulation_marks(0xE587, FontKind::Smufl),
            orn(Ornament::Schleifer)
        );
    }

    #[test]
    fn recognizes_tempo_marks() {
        let bpm = |runs: &[TextRun]| tempo(runs).map(|t| (t.tempo.bpm, t.has_words));
        assert_eq!(
            bpm(&[run(FontKind::Other, "♩ = 120")]),
            Some((120.0, false))
        );
        assert_eq!(bpm(&[run(FontKind::Other, "♩=96")]), Some((96.0, false)));
        assert_eq!(
            bpm(&[run(FontKind::Other, "♩ = ca. 100-112")]),
            Some((100.0, false))
        );
        // Maestro's half note, then the number in a text font.
        assert_eq!(
            bpm(&[run(FontKind::Maestro, "h"), run(FontKind::Other, " = 60")]),
            Some((120.0, false))
        );
        assert_eq!(
            bpm(&[
                run(FontKind::Other, "Andante ("),
                run(FontKind::Smufl, "\u{ECA7}"),
                run(FontKind::Other, " = 144)")
            ]),
            Some((72.0, true))
        );
        // A metric modulation, and a text-font "q", aren't tempos.
        assert_eq!(bpm(&[run(FontKind::Other, "♩ = ♪")]), None);
        assert_eq!(bpm(&[run(FontKind::Other, "q = 120")]), None);
        assert_eq!(bpm(&[run(FontKind::Other, "Allegro")]), None);
    }

    #[test]
    fn recognizes_navigation() {
        let nav = |runs: &[TextRun]| navigation(runs);
        assert_eq!(
            nav(&[run(FontKind::Smufl, "\u{E047}")]),
            Some(Navigation::Segno)
        );
        assert_eq!(nav(&[run(FontKind::Maestro, "Þ")]), Some(Navigation::Coda));
        assert_eq!(
            nav(&[run(FontKind::Other, "D.C. al Fine")]),
            Some(Navigation::DaCapoAlFine)
        );
        assert_eq!(
            nav(&[run(FontKind::Other, "Dal Segno")]),
            Some(Navigation::DalSegno)
        );
        assert_eq!(
            nav(&[run(FontKind::Other, "To Coda")]),
            Some(Navigation::ToCoda)
        );
        assert_eq!(
            nav(&[
                run(FontKind::Other, "To "),
                run(FontKind::Smufl, "\u{E048}")
            ]),
            Some(Navigation::ToCoda)
        );
        assert_eq!(
            nav(&[
                run(FontKind::Other, "D.S. al "),
                run(FontKind::Smufl, "\u{E048}")
            ]),
            Some(Navigation::DalSegnoAlCoda)
        );
        assert_eq!(nav(&[run(FontKind::Other, "Fine del primo tempo")]), None);
        // A Maestro "%" is a segno; in a text font it's a percent sign.
        assert_eq!(nav(&[run(FontKind::Other, "%")]), None);
    }

    #[test]
    fn recognizes_dynamics() {
        assert_eq!(
            dynamic(&[run(FontKind::Smufl, "\u{E52F}")]),
            Some(Dynamic::Ff)
        );
        assert_eq!(dynamic(&[run(FontKind::Maestro, "f")]), Some(Dynamic::F));
        // Mac files: pp is MacRoman 0xB9, read as 'π'.
        assert_eq!(dynamic(&[run(FontKind::Maestro, "π")]), Some(Dynamic::Pp));
        // Latin-1 files: ff is 0xC4, 'Ä'.
        assert_eq!(dynamic(&[run(FontKind::Maestro, "Ä")]), Some(Dynamic::Ff));
        // Separate glyphs spelling one dynamic.
        let sfz = [run(FontKind::Smufl, "\u{E524}\u{E522}\u{E525}")];
        assert_eq!(dynamic(&sfz), Some(Dynamic::Sfz));
        assert_eq!(
            dynamic(&[
                run(FontKind::Other, "subito "),
                run(FontKind::Smufl, "\u{E520}")
            ]),
            Some(Dynamic::P)
        );
        assert_eq!(dynamic(&[run(FontKind::Other, "Forte")]), Some(Dynamic::F));
        assert_eq!(dynamic(&[run(FontKind::Other, "poco f")]), None);
        assert_eq!(dynamic(&[run(FontKind::Other, "dolce")]), None);
    }
}
