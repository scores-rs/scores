use crate::convert::{
    FERMATA_TOKEN, dynamic_from_token, navigation_from_text, navigation_precedes_measure,
};
use chordpro::{Chunk, Line, Section, Song};
use scores_core::{
    ChordKind, ChordSymbol, Credits, Direction, Duration, Dynamic, Event, LossReport, Lyric,
    Measure, MeasureAttributes, Navigation, Note, NoteValue, Part, Pitch, Placement, Rest, Result,
    Score, ScoresError, Syllabic, Tie,
};
use std::str::FromStr;

/// What the reader substitutes for every `[chord]` before handing the text
/// to the `chordpro` crate - see [`extract_chords`].
const PLACEHOLDER_CHORD: &str = "[C]";

/// ChordPro has no notated rhythm at all - only chord symbols positioned in
/// lines of lyrics - so every chord becomes a fixed quarter-note [`Event`],
/// one measure per source line that contains at least one chord (chord-less
/// lines are skipped, their lyrics noted as lost).
///
/// Each event carries the chord as a [`ChordSymbol`] (parsed from the
/// chord's exact source text, see [`extract_chords`]) *and* is voiced as
/// notes via [`voice_chord`], so formats without chord symbols still get
/// something playable. `[N.C.]` becomes a rest carrying the no-chord
/// symbol. Bracketed text that isn't a chord symbol at all (e.g. a ChordPro
/// `[*annotation]`) is ignored.
///
/// The lyric text after a chord (up to the next one) becomes that chord's
/// [`Lyric`] in verse 1, trimmed; a chord inside a word (`Hel[G]lo`) splits
/// it into syllables. Text before a line's first chord has no event to go
/// on and is noted as lost.
///
/// Dynamics and fermatas ride along via [`crate::convert`]'s bolt-on
/// `<token>` convention: `<token>` markers at the very end of the text
/// before a chord mark that chord.
///
/// A `{comment: ...}` whose whole text is a navigation mark ("D.S. al
/// Coda", "Fine", "Segno", ...) is added to [`Measure::navigation`]:
/// segno/coda on the next measure, the jump/stop instructions on the
/// previous one (the placement [`crate::write`] uses). Other comments
/// become [`Direction`]s at the start of the next measure (or the end of
/// the last). A chorus (`{start_of_chorus}`) gives its first measure the
/// rehearsal mark "Chorus".
///
/// `{capo}` is read into [`Part::capo`]; `{subtitle}`/`{st}`,
/// `{lyricist}`, `{arranger}` and `{copyright}` (which the `chordpro`
/// crate's grammar rejects) are taken out before parsing, see
/// [`extract_credits`], and read into [`Score::credits`].
///
/// Lyrics with no chord to go on, chorus markings with no chord in them,
/// unreadable capos and bracketed text that isn't a chord are noted in
/// `losses`.
pub fn read(data: &[u8], losses: &mut LossReport) -> Result<Score> {
    let text = std::str::from_utf8(data)
        .map_err(|e| ScoresError::Parse(format!("input is not valid utf-8: {e}")))?;
    let (text, credits) = extract_credits(text);
    let (text, chord_texts) = extract_chords(&text);
    let song = Song::from_str(&without_empty_choruses(&text))
        .map_err(|e| ScoresError::Parse(format!("invalid ChordPro: {e}")))?;
    let mut chord_texts = chord_texts.into_iter();

    let mut measures: Vec<Measure> = Vec::new();
    let mut pending_navigation: Vec<Navigation> = Vec::new();
    let mut pending_directions: Vec<String> = Vec::new();
    let capo = match song.capo {
        // The crate's value for a capo that isn't a number.
        100 => {
            losses.note("capo");
            0
        }
        capo => capo,
    };
    for section in &song.song {
        let (paragraph, chorus) = match section {
            Section::Verse(paragraph) => (paragraph, false),
            Section::Chorus(paragraph) => (paragraph, true),
            Section::Comment(line) => {
                let text: String = line
                    .0
                    .iter()
                    .filter_map(|chunk| match chunk {
                        Chunk::Lyrics(text) => Some(text.as_str()),
                        _ => None,
                    })
                    .collect();
                if let Some(navigation) = navigation_from_text(&text) {
                    match measures.last_mut() {
                        Some(last) if !navigation_precedes_measure(navigation) => {
                            last.navigation.push(navigation);
                        }
                        _ => pending_navigation.push(navigation),
                    }
                } else if !text.trim().is_empty() {
                    pending_directions.push(text.trim().to_string());
                }
                continue;
            }
            _ => continue,
        };
        let first_measure = measures.len();
        for line in &paragraph.0 {
            let Some(events) = read_line(line, &mut chord_texts, losses) else {
                continue;
            };
            let mut measure = Measure::single_voice(
                (measures.len() + 1) as u32,
                MeasureAttributes::default(),
                events,
            );
            measure.navigation = std::mem::take(&mut pending_navigation);
            measure.directions = pending_directions
                .drain(..)
                .map(|text| direction(0.0, text))
                .collect();
            measures.push(measure);
        }
        if chorus {
            match measures.get_mut(first_measure) {
                Some(measure) => measure.rehearsal_mark = Some(CHORUS.to_string()),
                None => losses.note("chorus markings"),
            }
        }
    }

    // Trailing marks with no measure after them still belong to the song.
    let Some(last) = measures.last_mut() else {
        return Err(ScoresError::Parse(
            "ChordPro input contains no chords".into(),
        ));
    };
    last.navigation.extend(pending_navigation);
    let end = last.voices[0]
        .events
        .iter()
        .map(|e| e.duration().quarter_length())
        .sum();
    last.directions.extend(
        pending_directions
            .into_iter()
            .map(|text| direction(end, text)),
    );

    let title = (!song.title.is_empty()).then_some(song.title);
    // ChordPro has no dedicated composer field; `artist` is the closest equivalent.
    let composer = (!song.artist.is_empty()).then_some(song.artist);

    Ok(Score {
        pieces: Vec::new(),
        credits,
        title,
        composer,
        parts: vec![Part {
            capo,
            tuning: Vec::new(),
            staves: 1,
            short_name: None,
            id: "P1".to_string(),
            name: None,
            measures,
            instrument: Default::default(),
        }],
    })
}

/// The rehearsal mark a chorus is read as (and written from).
pub(crate) const CHORUS: &str = "Chorus";

fn direction(position: f64, text: String) -> Direction {
    Direction {
        position,
        text,
        placement: Placement::Above,
        staff: 0,
    }
}

/// One lyric line's chord events, each with the lyric after it; `None` if
/// the line has no chord.
fn read_line(
    line: &Line,
    chord_texts: &mut impl Iterator<Item = String>,
    losses: &mut LossReport,
) -> Option<Vec<Event>> {
    let mut events = Vec::new();
    // The lyric text after each event, and before the first.
    let mut texts: Vec<String> = Vec::new();
    let mut leading = String::new();
    let mut pending_dynamic: Option<Dynamic> = None;
    let mut pending_fermata = false;

    for chunk in &line.0 {
        match chunk {
            Chunk::Lyrics(text) => {
                let (lyric, markers) = split_markers(text);
                texts.last_mut().unwrap_or(&mut leading).push_str(lyric);
                pending_dynamic = None;
                pending_fermata = false;
                for marker in markers {
                    match marker {
                        Marker::Dynamic(d) => pending_dynamic = Some(d),
                        Marker::Fermata => pending_fermata = true,
                    }
                }
            }
            Chunk::Chord(_) => {
                // The crate only ever saw our placeholder here; the
                // real text comes from `extract_chords`, in the same order.
                let Some(text) = chord_texts.next() else {
                    continue;
                };
                let Some(symbol) = ChordSymbol::parse(&text) else {
                    losses.note(if text.trim_start().starts_with('*') {
                        "annotations"
                    } else {
                        "unreadable chord names"
                    });
                    continue;
                };
                events.push(chord_event(symbol, pending_dynamic.take(), pending_fermata));
                texts.push(String::new());
                pending_fermata = false;
            }
            _ => {}
        }
    }

    if events.is_empty() {
        if !leading.trim().is_empty() {
            losses.note("lyrics");
        }
        return None;
    }
    if !leading.trim().is_empty() {
        losses.note("lyrics before a line's first chord");
    }
    // A syllable goes on into the next if no space parts them.
    let joins_next = |i: usize| {
        let next = texts.get(i + 1).map_or("", String::as_str);
        let this = &texts[i];
        !this.trim().is_empty()
            && !this.ends_with(char::is_whitespace)
            && next.starts_with(|c: char| !c.is_whitespace())
    };
    let mut previous_continues = false;
    for (i, (event, text)) in events.iter_mut().zip(&texts).enumerate() {
        let text = text.trim();
        if text.is_empty() {
            previous_continues = false;
            continue;
        }
        let continues = joins_next(i);
        let lyric = Lyric {
            syllabic: Syllabic::after(previous_continues, continues),
            ..Lyric::new(1, text)
        };
        previous_continues = continues;
        match event.notes_mut().first_mut() {
            Some(note) => note.lyrics.push(lyric),
            None => losses.note("lyrics"),
        }
    }
    Some(events)
}

/// `text` without empty chorus blocks (`{soc}` followed by `{eoc}` with
/// only blank lines between), which make the `chordpro` crate panic.
fn without_empty_choruses(text: &str) -> String {
    let directive = |line: &str| {
        line.trim()
            .strip_prefix('{')
            .and_then(|d| d.strip_suffix('}'))
            .map(|d| d.trim().to_lowercase())
    };
    let is_start =
        |line: &str| matches!(directive(line).as_deref(), Some("soc" | "start_of_chorus"));
    let is_end = |line: &str| matches!(directive(line).as_deref(), Some("eoc" | "end_of_chorus"));
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < lines.len() {
        if is_start(lines[i]) {
            let mut j = i + 1;
            while j < lines.len() && lines[j].trim().is_empty() {
                j += 1;
            }
            if j < lines.len() && is_end(lines[j]) {
                i = j + 1;
                continue;
            }
        }
        out.push_str(lines[i]);
        i += 1;
    }
    out
}

/// Takes the `{subtitle}`, `{lyricist}`, `{arranger}` and `{copyright}`
/// directive lines out of `text` (the `chordpro` crate rejects any
/// directive it doesn't know), returning the rest and the credits they set.
fn extract_credits(text: &str) -> (String, Credits) {
    let mut out = String::with_capacity(text.len());
    let mut credits = Credits::default();
    for line in text.split_inclusive('\n') {
        let directive = line
            .trim()
            .strip_prefix('{')
            .and_then(|d| d.strip_suffix('}'))
            .and_then(|d| d.split_once(':'));
        let slot = directive.and_then(|(name, _)| match name.trim().to_lowercase().as_str() {
            "subtitle" | "st" => Some(&mut credits.subtitle),
            "lyricist" => Some(&mut credits.lyricist),
            "arranger" => Some(&mut credits.arranger),
            "copyright" => Some(&mut credits.copyright),
            _ => None,
        });
        match (slot, directive) {
            (Some(slot), Some((_, value))) => {
                let value = value.trim();
                if !value.is_empty() && slot.is_none() {
                    *slot = Some(value.to_string());
                }
            }
            _ => out.push_str(line),
        }
    }
    (out, credits)
}

/// The `chordpro` crate's chord grammar is far narrower than real-world
/// ChordPro: it loses spelling (`Eb` becomes `D#`) and qualities (`Cmaj7`
/// parses as `C7`), and rejects the *whole song* on anything it doesn't
/// know (`F#m7b5`, `C13`, `N.C.`). So every `[...]` in a lyric line is
/// swapped for [`PLACEHOLDER_CHORD`] before parsing, and its original text
/// returned alongside, in order - one entry per `Chunk::Chord` the crate
/// will produce in verse/chorus lines. `{...}` directives (whose own chords
/// end up in comment sections, which the reader doesn't voice) and `#`
/// comment lines are left untouched so the two sequences stay aligned.
fn extract_chords(text: &str) -> (String, Vec<String>) {
    let mut out = String::with_capacity(text.len());
    let mut chords = Vec::new();
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with('#') {
            out.push_str(line);
            continue;
        }
        let mut rest = line;
        while let Some(start) = rest.find(['[', '{']) {
            let close = if rest[start..].starts_with('[') {
                ']'
            } else {
                '}'
            };
            // An unclosed bracket is left as-is for the crate to reject.
            let Some(len) = rest[start..].find(close) else {
                break;
            };
            let end = start + len + 1;
            out.push_str(&rest[..start]);
            if close == ']' {
                chords.push(rest[start + 1..end - 1].to_string());
                out.push_str(PLACEHOLDER_CHORD);
            } else {
                out.push_str(&rest[start..end]);
            }
            rest = &rest[end..];
        }
        out.push_str(rest);
    }
    (out, chords)
}

enum Marker {
    Dynamic(Dynamic),
    Fermata,
}

/// Splits a lyric chunk into its lyric text and the `<token>` markers at
/// its very end (for the chord after it), in written order.
fn split_markers(text: &str) -> (&str, Vec<Marker>) {
    let mut rest = text;
    let mut markers = Vec::new();
    loop {
        let trimmed = rest.trim_end();
        let Some(open) = trimmed.strip_suffix('>').and_then(|t| t.rfind('<')) else {
            break;
        };
        let token = &trimmed[open + 1..trimmed.len() - 1];
        let marker = if token.eq_ignore_ascii_case(FERMATA_TOKEN) {
            Marker::Fermata
        } else if let Some(dynamic) = dynamic_from_token(token) {
            Marker::Dynamic(dynamic)
        } else {
            break;
        };
        markers.push(marker);
        rest = &trimmed[..open];
    }
    if markers.is_empty() {
        return (text, markers);
    }
    markers.reverse();
    (rest, markers)
}

fn chord_event(symbol: ChordSymbol, dynamic: Option<Dynamic>, fermata: bool) -> Event {
    let pitches = voice_chord(&symbol);
    let mut event = match pitches.len() {
        // Only "N.C." has no chord tones.
        0 => {
            let mut rest = Rest::new(Duration::new(NoteValue::Quarter));
            rest.fermata = fermata;
            Event::Rest(rest)
        }
        _ => {
            let mut notes: Vec<Note> = pitches
                .into_iter()
                .map(|pitch| {
                    let mut note = Note::new(pitch, Duration::new(NoteValue::Quarter), Tie::None);
                    note.dynamic = dynamic.clone();
                    note.fermata = fermata;
                    note
                })
                .collect();
            if notes.len() == 1 {
                Event::Note(notes.remove(0))
            } else {
                Event::Chord(notes)
            }
        }
    };
    event.set_chord_symbol(Some(symbol));
    event
}

/// Voices a chord symbol in close position from the root at or above middle
/// C (so the root is always the lowest chord tone, matching the writer's
/// "lowest note is the bass" recognition on the way back), with a slash
/// chord's bass an octave below. Pitches are spelled with flats if the root
/// is.
fn voice_chord(symbol: &ChordSymbol) -> Vec<Pitch> {
    let intervals = match &symbol.kind {
        ChordKind::Other(suffix) => base_kind(suffix).intervals(),
        kind => kind.intervals(),
    };
    let prefer_flats = symbol.root.alter < 0;
    let root_midi = 60 + i32::from(symbol.root.pitch_class());

    let mut pitches: Vec<Pitch> = intervals
        .iter()
        .map(|&offset| Pitch::from_midi_number(root_midi + i32::from(offset), prefer_flats))
        .collect();

    if let Some(bass) = symbol.bass
        && bass.pitch_class() != symbol.root.pitch_class()
        && !pitches.is_empty()
    {
        pitches.insert(
            0,
            Pitch::from_midi_number(48 + i32::from(bass.pitch_class()), bass.alter < 0),
        );
    }

    pitches
}

/// Suffixes [`ChordKind`] has no variant for (`7b9`, `madd9`, `maj7#11`)
/// are voiced as their longest recognizable leading quality (`7`, `m`,
/// `maj7`), cutting only where an alteration or added/suspended tone
/// begins - never mid-word, so `madd9` is `m` + `add9`, not `ma` + `dd9`.
/// Falls back to a major triad.
fn base_kind(suffix: &str) -> ChordKind {
    const MODIFIERS: [&str; 5] = ["add", "sus", "alt", "omit", "no"];
    for (end, _) in suffix.char_indices().rev() {
        let (head, rest) = suffix.split_at(end);
        let mid_word = rest.starts_with(|c: char| c.is_alphabetic() && c != 'b')
            && !MODIFIERS.iter().any(|m| rest.starts_with(m));
        if mid_word {
            continue;
        }
        let kind = ChordKind::from_suffix(head);
        if !matches!(kind, ChordKind::Other(_)) {
            return kind;
        }
    }
    ChordKind::Major
}
