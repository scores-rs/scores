//! Model features that only some formats can write, and a scan that
//! reports the ones a writer can't.
//!
//! A writer calls [`report_unwritten`] once with a predicate saying which
//! [`Feature`]s it writes; every use of another feature in the score is
//! noted in the [`LossReport`] under [`Feature::loss_name`], counted. The
//! writer itself still has to put something in their place (the nearest
//! clef, note value, ...): this only does the reporting, so it reads the
//! same in every format.

use std::borrow::Cow;

use crate::{
    BarlineType, Clef, CreditKind, Event, LossReport, Mode, Note, NoteValue, Score, TimeSymbol,
};

/// A model feature that not every format can write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feature {
    /// A clef (at a measure's start or partway through).
    Clef(Clef),
    /// A church mode (not plain major or minor).
    ChurchMode(Mode),
    /// A time signature drawn as a symbol or only a numerator.
    TimeSymbol(TimeSymbol),
    /// A composite meter: 3+2/8, or with `mixed_beat_types` 3/8+2/4.
    CompositeMeter { mixed_beat_types: bool },
    /// A note value outside whole to 64th.
    NoteValue(NoteValue),
    /// A barline style.
    Barline(BarlineType),
    /// A grace note with a slash (an acciaccatura).
    GraceSlash,
    /// A cue note or rest.
    Cue,
    /// A dotted or dashed slur.
    SlurStyle,
    /// A clef change partway through a measure.
    ClefChange,
    /// A lyric syllable.
    Lyric,
    /// A credit beyond title and composer.
    Credit(CreditKind),
    /// A part's short name.
    ShortName,
    /// A text direction.
    Direction,
    /// A rehearsal mark.
    RehearsalMark,
    /// A technical mark, by kind: fingerings, string numbers, bowings,
    /// harmonics, open and stopped marks, others.
    Technical(TechnicalKind),
    /// A rolled chord.
    Arpeggio,
    /// A line between notes (counted at its start).
    Spanner(SpannerType),
    /// A two-note tremolo.
    TremoloPair,
    /// A stringed instrument's tuning or capo (once per part).
    Tuning,
    /// A note's string and fret.
    TabPosition,
    /// A further piece in the file ([`Score::pieces`]), counted once
    /// each. A writer that can't take them writes the first piece only.
    Piece,
}

/// [`crate::Technical`] without its data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TechnicalKind {
    Fingering,
    StringNumber,
    Bowing,
    Harmonic,
    OpenOrStopped,
    Other,
}

impl TechnicalKind {
    pub fn of(technical: &crate::Technical) -> Self {
        use crate::Technical as T;
        match technical {
            T::Fingering(_) => TechnicalKind::Fingering,
            T::StringNumber(_) => TechnicalKind::StringNumber,
            T::UpBow | T::DownBow => TechnicalKind::Bowing,
            T::Harmonic => TechnicalKind::Harmonic,
            T::OpenString | T::Stopped => TechnicalKind::OpenOrStopped,
            T::Other(_) => TechnicalKind::Other,
        }
    }
}

/// [`crate::SpannerKind`] without its data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpannerType {
    Ottava,
    Pedal,
    Glissando,
    Line,
}

impl SpannerType {
    pub fn of(kind: &crate::SpannerKind) -> Self {
        use crate::SpannerKind as K;
        match kind {
            K::Ottava(_) => SpannerType::Ottava,
            K::Pedal { .. } => SpannerType::Pedal,
            K::Glissando { .. } => SpannerType::Glissando,
            K::Line { .. } => SpannerType::Line,
        }
    }
}

impl Feature {
    /// The name a writer that can't write this notes it as lost under.
    pub fn loss_name(self) -> &'static str {
        match self {
            Feature::Clef(clef) => match clef {
                Clef::TrebleTwoOctavesDown | Clef::TrebleTwoOctavesUp => "15ma and 15mb clefs",
                Clef::Soprano => "soprano clefs",
                Clef::MezzoSoprano => "mezzo-soprano clefs",
                Clef::BaritoneC | Clef::BaritoneF => "baritone clefs",
                Clef::FrenchViolin => "French violin clefs",
                Clef::Tab => "tablature clefs",
                Clef::Blank => "blank clefs",
                Clef::Alto | Clef::Tenor => "C clefs",
                Clef::Percussion => "percussion clefs",
                Clef::TrebleOctaveDown
                | Clef::TrebleOctaveUp
                | Clef::BassOctaveDown
                | Clef::BassOctaveUp => "clef octave marks",
                Clef::Treble | Clef::Bass => "clefs",
            },
            Feature::ChurchMode(_) => "church modes",
            Feature::TimeSymbol(_) => "common and cut time symbols",
            Feature::CompositeMeter { .. } => "composite meters",
            Feature::NoteValue(value) => match value {
                NoteValue::Maxima | NoteValue::Long | NoteValue::Breve => "breves and longer notes",
                _ => "128th and 256th notes",
            },
            Feature::Barline(kind) => match kind {
                BarlineType::LightHeavyLight => "thin-thick-thin barlines",
                BarlineType::Tick | BarlineType::Short => "tick and short barlines",
                BarlineType::Dotted | BarlineType::Dashed => "dotted and dashed barlines",
                _ => "barline styles",
            },
            Feature::GraceSlash => "grace-note slashes",
            Feature::Cue => "cue notes",
            Feature::SlurStyle => "dotted and dashed slurs",
            Feature::ClefChange => "mid-measure clef changes",
            Feature::Lyric => "lyrics",
            Feature::Credit(kind) => match kind {
                CreditKind::Subtitle => "subtitles",
                CreditKind::Lyricist => "lyricists",
                CreditKind::Arranger => "arrangers",
                CreditKind::Copyright => "copyright notices",
            },
            Feature::ShortName => "short instrument names",
            Feature::Direction => "text directions",
            Feature::RehearsalMark => "rehearsal marks",
            Feature::Technical(kind) => match kind {
                TechnicalKind::Fingering => "fingerings",
                TechnicalKind::StringNumber => "string numbers",
                TechnicalKind::Bowing => "bowings",
                TechnicalKind::Harmonic => "harmonics",
                TechnicalKind::OpenOrStopped => "open and stopped marks",
                TechnicalKind::Other => "technical marks",
            },
            Feature::Arpeggio => "arpeggios",
            Feature::Spanner(kind) => match kind {
                SpannerType::Ottava => "ottavas",
                SpannerType::Pedal => "pedal marks",
                SpannerType::Glissando => "glissandos",
                SpannerType::Line => "lines between notes",
            },
            Feature::TremoloPair => "two-note tremolos",
            Feature::Tuning => "string tunings and capos",
            Feature::TabPosition => "tablature strings and frets",
            Feature::Piece => "further pieces",
        }
    }
}

/// Every [`Feature`] the score uses, once per use.
pub fn features(score: &Score) -> Vec<Feature> {
    let mut out = Vec::new();
    out.extend(score.credits.iter().map(|(kind, _)| Feature::Credit(kind)));
    out.extend(score.pieces.iter().map(|_| Feature::Piece));
    for part in &score.parts {
        if !part.tuning.is_empty() || part.capo > 0 {
            out.push(Feature::Tuning);
        }
        if part.short_name.is_some() {
            out.push(Feature::ShortName);
        }
        for measure in &part.measures {
            out.extend(measure.directions.iter().map(|_| Feature::Direction));
            if measure.rehearsal_mark.is_some() {
                out.push(Feature::RehearsalMark);
            }
            let attributes = &measure.attributes;
            if let Some(clef) = attributes.clef {
                out.push(Feature::Clef(clef));
            }
            for change in &measure.clef_changes {
                out.push(Feature::ClefChange);
                out.push(Feature::Clef(change.clef));
            }
            if let Some(key) = attributes.key_signature
                && key.mode.is_church_mode()
            {
                out.push(Feature::ChurchMode(key.mode));
            }
            if let Some(time) = attributes.time_signature {
                if time.symbol != TimeSymbol::Numbers {
                    out.push(Feature::TimeSymbol(time.symbol));
                }
                if let Some(composite) = time.composite {
                    out.push(Feature::CompositeMeter {
                        mixed_beat_types: !composite.shares_beat_type(),
                    });
                }
            }
            if measure.barline.kind != BarlineType::Regular {
                out.push(Feature::Barline(measure.barline.kind));
            }
            for event in measure.voices.iter().flat_map(|v| &v.events) {
                let value = event.duration().base;
                if !NoteValue::COMMON.contains(&value) {
                    out.push(Feature::NoteValue(value));
                }
                match event {
                    Event::Rest(rest) => {
                        if rest.cue {
                            out.push(Feature::Cue);
                        }
                    }
                    Event::Note(note) => note_features(note, &mut out),
                    Event::Chord(notes) => {
                        if let Some(first) = notes.first() {
                            note_features(first, &mut out);
                        }
                    }
                }
            }
        }
    }
    out
}

fn note_features(note: &Note, out: &mut Vec<Feature>) {
    if note.grace && note.grace_slash {
        out.push(Feature::GraceSlash);
    }
    if note.cue {
        out.push(Feature::Cue);
    }
    if note.slur.starts() && note.slur_style != crate::LineStyle::Solid {
        out.push(Feature::SlurStyle);
    }
    out.extend(note.lyrics.iter().map(|_| Feature::Lyric));
    out.extend(
        note.technical
            .iter()
            .map(|t| Feature::Technical(TechnicalKind::of(t))),
    );
    if note.arpeggio.is_some() {
        out.push(Feature::Arpeggio);
    }
    out.extend(
        note.spanners
            .iter()
            .filter(|s| s.edge == crate::SpanEdge::Start)
            .map(|s| Feature::Spanner(SpannerType::of(&s.kind))),
    );
    if note
        .ornaments
        .iter()
        .any(|o| matches!(o, crate::Ornament::TremoloPair(_)))
    {
        out.push(Feature::TremoloPair);
    }
    if note.tab.is_some() {
        out.push(Feature::TabPosition);
    }
}

/// Notes every use of a feature `can_write` rejects in `losses`, counted
/// under its [`Feature::loss_name`].
pub fn report_unwritten(
    score: &Score,
    can_write: impl Fn(Feature) -> bool,
    losses: &mut LossReport,
) {
    for feature in features(score) {
        if !can_write(feature) {
            losses.note(feature.loss_name());
        }
    }
}

/// `score` for a writer with one staff per part: every multi-staff part
/// split into one part per staff ([`Score::with_single_staff_parts`]),
/// each such part noted in `losses` as "multi-staff parts" and every
/// cross-staff note as "cross-staff notes".
pub fn single_staff_parts<'a>(score: &'a Score, losses: &mut LossReport) -> Cow<'a, Score> {
    for part in score.parts.iter().filter(|p| p.is_multi_staff()) {
        losses.note("multi-staff parts (written as one part per staff)");
        let cross = part
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.events)
            .flat_map(Event::notes)
            .filter(|n| n.staff.is_some())
            .count();
        if cross > 0 {
            losses.note_n("cross-staff notes", cross);
        }
    }
    score.with_single_staff_parts()
}

/// The clefs every format has had since before the model grew the rest:
/// treble, bass, alto, tenor, percussion and the 8va/8vb treble and bass.
pub fn is_classic_clef(clef: Clef) -> bool {
    matches!(
        clef,
        Clef::Treble
            | Clef::Bass
            | Clef::Alto
            | Clef::Tenor
            | Clef::Percussion
            | Clef::TrebleOctaveDown
            | Clef::TrebleOctaveUp
            | Clef::BassOctaveDown
            | Clef::BassOctaveUp
    )
}

/// The nearest classic clef ([`is_classic_clef`]) to `clef`, for formats
/// that have no other: C clefs become alto, the baritone F clef bass, the
/// French violin clef and blank staves treble, 15ma/15mb clefs 8va/8vb, tab
/// clefs treble.
pub fn nearest_classic_clef(clef: Clef) -> Clef {
    match clef {
        Clef::Soprano | Clef::MezzoSoprano | Clef::BaritoneC => Clef::Alto,
        Clef::BaritoneF => Clef::Bass,
        Clef::FrenchViolin | Clef::Blank | Clef::Tab => Clef::Treble,
        Clef::TrebleTwoOctavesDown => Clef::TrebleOctaveDown,
        Clef::TrebleTwoOctavesUp => Clef::TrebleOctaveUp,
        other => other,
    }
}

/// `value` brought into whole to 64th, for formats that have no other.
pub fn nearest_common_value(value: NoteValue) -> NoteValue {
    match value {
        NoteValue::Maxima | NoteValue::Long | NoteValue::Breve => NoteValue::Whole,
        NoteValue::OneHundredTwentyEighth | NoteValue::TwoHundredFiftySixth => {
            NoteValue::SixtyFourth
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ClefChange, Duration, KeySignature, Measure, MeasureAttributes, Part, Pitch, Rest, Step,
        Tie, TimeSignature,
    };

    #[test]
    fn splits_multi_staff_parts_for_single_staff_writers() {
        let mut crossing = Note::new(
            Pitch::new(Step::C, 0, 3),
            Duration::new(NoteValue::Whole),
            Tie::None,
        );
        crossing.staff = Some(1);
        let measure =
            Measure::single_voice(1, MeasureAttributes::default(), vec![Event::Note(crossing)]);
        let mut score = Score {
            parts: vec![Part {
                staves: 2,
                measures: vec![measure],
                ..Part::default()
            }],
            ..Score::default()
        };
        let mut losses = LossReport::new();
        assert_eq!(single_staff_parts(&score, &mut losses).parts.len(), 2);
        assert_eq!(
            losses.get("multi-staff parts (written as one part per staff)"),
            1
        );
        assert_eq!(losses.get("cross-staff notes"), 1);

        score.parts[0].staves = 1;
        let mut losses = LossReport::new();
        assert!(matches!(
            single_staff_parts(&score, &mut losses),
            Cow::Borrowed(_)
        ));
        assert!(losses.is_empty());
    }

    #[test]
    fn reports_only_what_the_writer_lacks() {
        let mut grace = Note::new(
            Pitch::new(Step::C, 0, 4),
            Duration::new(NoteValue::Eighth),
            Tie::None,
        );
        grace.grace = true;
        grace.grace_slash = true;
        let mut cue = Rest::new(Duration::new(NoteValue::Breve));
        cue.cue = true;
        let mut time = TimeSignature::new(4, 4);
        time.symbol = TimeSymbol::Common;
        let mut measure = Measure::single_voice(
            1,
            MeasureAttributes {
                lower_clefs: Vec::new(),
                clef: Some(Clef::Soprano),
                key_signature: Some(KeySignature {
                    fifths: 0,
                    mode: Mode::Dorian,
                }),
                time_signature: Some(time),
                tempo: None,
            },
            vec![Event::Note(grace), Event::Rest(cue)],
        );
        measure.clef_changes.push(ClefChange {
            staff: 0,
            position: 2.0,
            clef: Clef::Bass,
        });
        let score = Score {
            parts: vec![Part {
                measures: vec![measure],
                ..Part::default()
            }],
            ..Score::default()
        };
        let mut losses = LossReport::new();
        report_unwritten(
            &score,
            |f| matches!(f, Feature::Clef(c) if is_classic_clef(c)),
            &mut losses,
        );
        assert_eq!(losses.get("soprano clefs"), 1, "{losses}");
        assert_eq!(losses.get("clefs"), 0, "{losses}");
        assert_eq!(losses.get("mid-measure clef changes"), 1, "{losses}");
        assert_eq!(losses.get("church modes"), 1, "{losses}");
        assert_eq!(losses.get("common and cut time symbols"), 1, "{losses}");
        assert_eq!(losses.get("breves and longer notes"), 1, "{losses}");
        assert_eq!(losses.get("grace-note slashes"), 1, "{losses}");
        assert_eq!(losses.get("cue notes"), 1, "{losses}");
    }
}
