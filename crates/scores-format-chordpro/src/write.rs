use crate::convert::{
    FERMATA_TOKEN, dynamic_to_token, navigation_precedes_measure, navigation_to_text,
};
use crate::read::CHORUS;
use scores_core::{
    ChordKind, ChordRoot, ChordSymbol, Dynamic, Event, LossReport, Lyric, Measure, Part, Pitch,
    Result, Score,
};
use scores_core::{Feature, report_unwritten};

/// Chord qualities [`recognize_chord`] tries to match a note set against.
/// Matching is by exact pitch-class set, so order doesn't matter.
const RECOGNIZED_KINDS: &[ChordKind] = &[
    ChordKind::Major,
    ChordKind::Minor,
    ChordKind::Augmented,
    ChordKind::Diminished,
    ChordKind::Dominant,
    ChordKind::MajorSeventh,
    ChordKind::MinorSeventh,
    ChordKind::DiminishedSeventh,
    ChordKind::AugmentedSeventh,
    ChordKind::HalfDiminished,
    ChordKind::MajorMinor,
    ChordKind::MajorSixth,
    ChordKind::MinorSixth,
    ChordKind::DominantNinth,
    ChordKind::MajorNinth,
    ChordKind::MinorNinth,
    ChordKind::Dominant11th,
    ChordKind::Major11th,
    ChordKind::Minor11th,
    ChordKind::Dominant13th,
    ChordKind::Major13th,
    ChordKind::Minor13th,
    ChordKind::SuspendedSecond,
    ChordKind::SuspendedFourth,
    ChordKind::Power,
];

/// ChordPro is a chords+lyrics lead-sheet format with no multi-part concept
/// and no notated rhythm, so only one part is written, one chord line per
/// measure, in one of two modes:
///
/// - **Chord-symbol mode**, if any part carries a [`ChordSymbol`] anywhere:
///   the first such part is written as its chord symbols only (from all
///   voices, in onset order), since in a lead sheet the notes under the
///   symbols are the melody, not the harmony. Events without a symbol are
///   skipped, as are measures with no symbol at all (a chord simply holds
///   until the next one, which is all a ChordPro reader can assume anyway).
/// - **Pitch-set mode** otherwise: the first part's first voice, with every
///   event reduced to a chord symbol via [`recognize_chord`] - a
///   best-effort reverse of what the reader does, not a full harmonic
///   analyzer. Rests become a blank chord position.
///
/// The lyrics of one verse (the lowest the part has; one voice's per
/// measure) are written after the chords they fall under, in onset order:
/// a syllable that goes on into the next word part is written without a
/// space (`Hel[G]lo`). A chord with no lyric after it gets a single space,
/// to keep the output valid, readable ChordPro.
///
/// Dynamics/fermatas of a written event (from the first note of a chord,
/// the note itself, or a rest's fermata) are written as this crate's
/// bolt-on `<token>` marker convention - see [`crate::convert`]. A
/// measure's navigation marks are each written as a standard
/// `{comment: ...}` line before (segno, coda) or after (D.C., D.S., Fine,
/// To Coda) its chord line, and its text directions as `{comment: ...}`
/// lines before it.
///
/// A "Chorus" rehearsal mark starts a `{start_of_chorus}` block that runs
/// to the next rehearsal mark (or a comment, which can't stand inside
/// one); other rehearsal marks start a new paragraph with the mark as a
/// comment. The capo, subtitle, lyricist, arranger and copyright are
/// written as `{capo}`, `{subtitle}`, `{lyricist}`, `{arranger}` and
/// `{copyright}` directives.
///
/// ChordPro has no transposing instruments, so a transposing part's chords
/// are written at concert pitch (a B♭ clarinet part's written `D7` as `C7`).
///
/// What a chord chart can't hold is noted in `losses`: notes without a
/// chord symbol, other parts and voices, lyrics of other verses, repeats
/// and endings, dynamics and fermatas no marker carries, and pitch sets
/// named only approximately.
pub fn write(score: &Score, losses: &mut LossReport) -> Result<Vec<u8>> {
    let score = scores_core::single_staff_parts(score, losses);
    let score: &Score = &score;
    let score = &score.at_concert_pitch();
    let symbol_index = score.parts.iter().position(has_chord_symbols);
    let written_index = symbol_index.or((!score.parts.is_empty()).then_some(0));
    let written = written_index.map(|i| &score.parts[i]);

    // Notation-only features have no place here and aren't losses; texts
    // the writer doesn't take are. Lyrics, directions, rehearsal marks and
    // the capo are written for the written part only: the other parts'
    // are counted next, the written part's lyrics and tuning below.
    report_unwritten(score, |feature| feature != Feature::Piece, losses);
    let others = Score {
        parts: score
            .parts
            .iter()
            .enumerate()
            .filter(|(i, _)| Some(*i) != written_index)
            .map(|(_, p)| p.clone())
            .collect(),
        ..Score::default()
    };
    report_unwritten(
        &others,
        |feature| {
            !matches!(
                feature,
                Feature::Lyric | Feature::Direction | Feature::RehearsalMark | Feature::Tuning
            )
        },
        losses,
    );

    let mut out = String::new();
    let mut directive = |name: &str, value: &str| {
        out.push_str(&format!("{{{name}: {}}}\n", directive_text(value)));
    };
    if let Some(title) = &score.title {
        directive("title", title);
    }
    if let Some(subtitle) = &score.credits.subtitle {
        directive("subtitle", subtitle);
    }
    if let Some(composer) = &score.composer {
        directive("artist", composer);
    }
    for (name, value) in [
        ("lyricist", &score.credits.lyricist),
        ("arranger", &score.credits.arranger),
        ("copyright", &score.credits.copyright),
    ] {
        if let Some(value) = value {
            directive(name, value);
        }
    }
    if let Some(part) = written {
        if part.capo > 0 {
            directive("capo", &part.capo.to_string());
        }
        if !part.tuning.is_empty() {
            losses.note(Feature::Tuning.loss_name());
        }
    }
    out.push('\n');

    if let Some(part) = written {
        losses.note_n(
            "extra parts",
            score
                .parts
                .iter()
                .filter(|p| !std::ptr::eq(*p, part) && has_notes(p))
                .count(),
        );
        let verse = part
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.events)
            .flat_map(|e| e.notes().first())
            .flat_map(|n| &n.lyrics)
            .map(|l| l.verse)
            .min();
        let mut lyrics_written = 0;
        let mut chorus = Chorus::Closed;
        for measure in &part.measures {
            note_measure_losses(measure, symbol_index.is_some(), losses);
            if let Some(mark) = &measure.rehearsal_mark {
                if chorus == Chorus::Pending {
                    losses.note("chorus markings");
                }
                chorus.close(&mut out);
                out.push('\n');
                if mark.trim().eq_ignore_ascii_case(CHORUS) {
                    chorus = Chorus::Pending;
                } else {
                    losses.note("rehearsal marks, written as comments");
                    out.push_str(&comment(mark));
                }
            }
            let navigation = &measure.navigation;
            let before: Vec<String> = navigation
                .iter()
                .filter(|&&n| navigation_precedes_measure(n))
                .map(|&n| comment(navigation_to_text(n)))
                .chain(measure.directions.iter().map(|d| comment(&d.text)))
                .collect();
            if !before.is_empty() {
                // A chorus block can't hold comments.
                if chorus == Chorus::Pending {
                    losses.note("chorus markings");
                }
                chorus.close(&mut out);
                out.push_str(&before.concat());
            }

            let items = if symbol_index.is_some() {
                symbol_items(measure, verse)
            } else {
                pitch_set_items(measure, verse)
            };
            let lyrics = items
                .iter()
                .filter_map(|item| match item {
                    Item::Lyric(lyric) => Some(lyric),
                    Item::Chord(..) => None,
                })
                .inspect(|lyric| {
                    if lyric.label.is_some() {
                        losses.note("lyric labels");
                    }
                })
                .count();
            lyrics_written += lyrics;
            let line = render(&items);
            if !line.is_empty() {
                if chorus == Chorus::Pending {
                    out.push_str("{start_of_chorus}\n");
                    chorus = Chorus::Open;
                }
                out.push_str(&line);
                out.push('\n');
            }

            let after: Vec<String> = navigation
                .iter()
                .filter(|&&n| !navigation_precedes_measure(n))
                .map(|&n| comment(navigation_to_text(n)))
                .collect();
            if !after.is_empty() {
                chorus.close(&mut out);
                out.push_str(&after.concat());
            }
        }
        if chorus == Chorus::Pending {
            losses.note("chorus markings");
        }
        chorus.close(&mut out);
        let in_part = part
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.events)
            .flat_map(|e| e.notes().first())
            .map(|n| n.lyrics.len())
            .sum::<usize>();
        losses.note_n(
            Feature::Lyric.loss_name(),
            in_part.saturating_sub(lyrics_written),
        );
    }

    Ok(out.into_bytes())
}

/// Where the writer is with a chorus block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Chorus {
    Closed,
    /// A chorus begins at the next line written (a block with no line in
    /// it would trip up the `chordpro` crate).
    Pending,
    Open,
}

impl Chorus {
    fn close(&mut self, out: &mut String) {
        if *self == Chorus::Open {
            out.push_str("{end_of_chorus}\n");
        }
        *self = Chorus::Closed;
    }
}

fn comment(text: &str) -> String {
    format!("{{comment: {}}}\n", directive_text(text))
}

/// `text` without what would end a directive or start a chord in it.
fn directive_text(text: &str) -> String {
    text.chars()
        .map(|c| if matches!(c, '\n' | '\r') { ' ' } else { c })
        .filter(|c| !matches!(c, '[' | ']' | '{' | '}'))
        .collect::<String>()
        .trim()
        .to_string()
}

/// One piece of a chord line.
enum Item<'a> {
    /// A chord (`None`: a blank chord position), with the event whose
    /// markers go before it.
    Chord(Option<ChordSymbol>, &'a Event),
    Lyric(&'a Lyric),
}

/// Writes `items` as a chord line: each chord followed directly by the
/// lyric under it (or a space if none), each syllable by a space unless
/// its word goes on.
fn render(items: &[Item]) -> String {
    let mut line = String::new();
    for (i, item) in items.iter().enumerate() {
        match item {
            Item::Chord(symbol, event) => {
                push_markers(&mut line, event);
                match symbol {
                    Some(symbol) => line.push_str(&format!("[{}]", chord_text(symbol))),
                    None => line.push(' '),
                }
                if !matches!(items.get(i + 1), Some(Item::Lyric(_))) {
                    line.push(' ');
                }
            }
            Item::Lyric(lyric) => {
                line.extend(
                    lyric
                        .text
                        .chars()
                        .filter(|c| !matches!(c, '[' | ']' | '{' | '}' | '<' | '>' | '\n' | '\r')),
                );
                if !lyric.syllabic.continues() {
                    line.push(' ');
                }
            }
        }
    }
    line
}

/// The lyric of `verse` on `event`, if any.
fn lyric_of(event: &Event, verse: Option<u8>) -> Option<&Lyric> {
    let verse = verse?;
    event
        .notes()
        .first()?
        .lyrics
        .iter()
        .find(|l| l.verse == verse && !l.text.trim().is_empty())
}

fn has_notes(part: &Part) -> bool {
    part.measures
        .iter()
        .flat_map(|m| &m.voices)
        .flat_map(|v| &v.events)
        .any(|e| !matches!(e, Event::Rest(_)))
}

/// Notes in `losses` what of `measure` its chord line leaves out, written
/// in chord-symbol mode if `symbols` and in pitch-set mode otherwise.
fn note_measure_losses(measure: &Measure, symbols: bool, losses: &mut LossReport) {
    if measure.barline.repeat_end.is_some() {
        losses.note("repeats");
    }
    if measure.barline.ending.is_some() {
        losses.note("endings");
    }
    for (index, voice) in measure.voices.iter().enumerate() {
        // Pitch-set mode writes the first voice only.
        if !symbols && index > 0 {
            if voice.events.iter().any(|e| !matches!(e, Event::Rest(_))) {
                losses.note("extra voices");
            }
            continue;
        }
        for event in &voice.events {
            let written = !symbols || event.chord_symbol().is_some();
            if !written && !matches!(event, Event::Rest(_)) {
                losses.note("notes without a chord symbol");
            }
            let (dynamic, fermata) = match event {
                Event::Note(note) => (note.dynamic.as_ref(), note.fermata),
                Event::Chord(notes) => notes
                    .first()
                    .map_or((None, false), |n| (n.dynamic.as_ref(), n.fermata)),
                Event::Rest(rest) => (None, rest.fermata),
            };
            if dynamic.is_some_and(|d| !written || dynamic_to_token(d).is_none()) {
                losses.note("dynamics");
            }
            if fermata && !written {
                losses.note("fermatas");
            }
            if !symbols {
                match event {
                    Event::Note(_) => losses.note("single notes, written as major chords"),
                    Event::Chord(notes) => {
                        let pitches: Vec<Pitch> = notes.iter().map(|n| n.pitch).collect();
                        if recognize_chord_exactly(&pitches).is_none() {
                            losses.note("unrecognized chords, written as major chords");
                        }
                    }
                    Event::Rest(_) => {}
                }
            }
        }
    }
}

fn has_chord_symbols(part: &Part) -> bool {
    part.measures
        .iter()
        .flat_map(|m| &m.voices)
        .flat_map(|v| &v.events)
        .any(|e| e.chord_symbol().is_some())
}

/// A measure's chord symbols from all its voices, merged by onset (a stable
/// sort, so simultaneous symbols keep voice order; an identical symbol at
/// the same onset in another voice is written once), with the lyrics of
/// `verse` from the first voice that has any, each after the chords at its
/// onset.
fn symbol_items(measure: &Measure, verse: Option<u8>) -> Vec<Item<'_>> {
    let lyric_voice = measure
        .voices
        .iter()
        .position(|v| v.events.iter().any(|e| lyric_of(e, verse).is_some()));
    // (onset, lyric after chords, item)
    let mut items: Vec<(f64, bool, Item)> = Vec::new();
    for (index, voice) in measure.voices.iter().enumerate() {
        let mut onset = 0.0;
        for event in &voice.events {
            if let Some(symbol) = event.chord_symbol() {
                let duplicate = items.iter().any(|(o, _, item)| {
                    *o == onset && matches!(item, Item::Chord(Some(s), _) if s == symbol)
                });
                if !duplicate {
                    items.push((onset, false, Item::Chord(Some(symbol.clone()), event)));
                }
            }
            if Some(index) == lyric_voice
                && let Some(lyric) = lyric_of(event, verse)
            {
                items.push((onset, true, Item::Lyric(lyric)));
            }
            if !is_grace(event) {
                onset += event.duration().quarter_length();
            }
        }
    }
    items.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    items.into_iter().map(|(_, _, item)| item).collect()
}

fn pitch_set_items(measure: &Measure, verse: Option<u8>) -> Vec<Item<'_>> {
    let mut items = Vec::new();
    let Some(voice) = measure.voices.first() else {
        return items;
    };
    for event in &voice.events {
        let pitches: Vec<Pitch> = match event {
            Event::Note(note) => vec![note.pitch],
            Event::Chord(notes) => notes.iter().map(|n| n.pitch).collect(),
            Event::Rest(_) => Vec::new(),
        };
        items.push(Item::Chord(recognize_chord(&pitches), event));
        if let Some(lyric) = lyric_of(event, verse) {
            items.push(Item::Lyric(lyric));
        }
    }
    items
}

fn is_grace(event: &Event) -> bool {
    match event {
        Event::Note(note) => note.grace,
        Event::Chord(notes) => notes.first().is_some_and(|n| n.grace),
        Event::Rest(_) => false,
    }
}

fn push_markers(line: &mut String, event: &Event) {
    let (dynamic, fermata): (Option<&Dynamic>, bool) = match event {
        Event::Note(note) => (note.dynamic.as_ref(), note.fermata),
        Event::Chord(notes) => notes
            .first()
            .map_or((None, false), |n| (n.dynamic.as_ref(), n.fermata)),
        Event::Rest(rest) => (None, rest.fermata),
    };
    if let Some(token) = dynamic.and_then(dynamic_to_token) {
        line.push_str(&format!("<{token}>"));
    }
    if fermata {
        line.push_str(&format!("<{FERMATA_TOKEN}>"));
    }
}

/// A chord symbol's text form, minus any characters that would break out
/// of the `[...]` it's written in (only possible in a verbatim
/// [`ChordKind::Other`] suffix from another format).
fn chord_text(symbol: &ChordSymbol) -> String {
    symbol
        .to_string()
        .chars()
        .filter(|c| !matches!(c, '[' | ']' | '{' | '}' | '\n' | '\r'))
        .collect()
}

/// Matches the note set's pitch-class set exactly against each
/// [`RECOGNIZED_KINDS`] entry, trying the lowest note as root first (so a
/// root-position chord is never misnamed as an inversion of another, e.g.
/// A-C-E-G is `Am7`, not `C6/A`) and then every other pitch class present
/// (giving a slash chord). Falls back to a bare major triad on the lowest
/// note if nothing matches; `None` for an empty set (a rest). The root and
/// bass keep the spelling of the notes they came from.
fn recognize_chord(pitches: &[Pitch]) -> Option<ChordSymbol> {
    recognize_chord_exactly(pitches).or_else(|| {
        let lowest = pitches.iter().min_by_key(|p| p.to_midi_number())?;
        // Spelled like the first note of the lowest note's pitch class.
        let root = pitches
            .iter()
            .find(|p| pitch_class(p) == pitch_class(lowest))?;
        Some(ChordSymbol::new(
            ChordRoot::new(root.step, root.alter),
            ChordKind::Major,
        ))
    })
}

/// [`recognize_chord`] without its fallback to a major triad.
fn recognize_chord_exactly(pitches: &[Pitch]) -> Option<ChordSymbol> {
    let lowest = pitches.iter().min_by_key(|p| p.to_midi_number())?;
    let bass_class = pitch_class(lowest);
    let root_of = |class: u8| {
        let pitch = pitches
            .iter()
            .find(|p| pitch_class(p) == class)
            .expect("class taken from pitches");
        ChordRoot::new(pitch.step, pitch.alter)
    };

    let mut classes: Vec<u8> = pitches.iter().map(pitch_class).collect();
    classes.sort_unstable();
    classes.dedup();
    // Lowest note's class first; the rest keep ascending order.
    let mut roots = classes.clone();
    roots.sort_by_key(|&c| c != bass_class);

    for &root_class in &roots {
        for kind in RECOGNIZED_KINDS {
            let mut kind_classes: Vec<u8> = kind
                .intervals()
                .iter()
                .map(|i| (root_class + i) % 12)
                .collect();
            kind_classes.sort_unstable();
            kind_classes.dedup();
            if kind_classes == classes {
                let mut symbol = ChordSymbol::new(root_of(root_class), kind.clone());
                if root_class != bass_class {
                    symbol.bass = Some(root_of(bass_class));
                }
                return Some(symbol);
            }
        }
    }

    None
}

fn pitch_class(pitch: &Pitch) -> u8 {
    pitch.to_midi_number().rem_euclid(12) as u8
}
