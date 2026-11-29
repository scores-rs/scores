//! Converts an [`abc_parser`] parse tree into a [`Score`].
//!
//! `abc_parser` handles the actual ABC grammar (accidentals, octave marks,
//! ties, chords, tuplets, broken rhythm, decorations, comments, ...); this
//! module only maps its AST onto our format-agnostic model.
//!
//! Each tune (`X:`) is a piece: the first one is the [`Score`] itself, the
//! rest its [`Score::pieces`]. Its header gives the title (`T:`), a second
//! `T:` the subtitle, `C:` the composer (a `C:` line labelled `Words:` or
//! `arr.` the lyricist or arranger) and `%%abc-copyright` the copyright.
//!
//! Each voice (`V:`) is a part of its own unless a `%%score`/`%%staves`
//! directive groups them: `(1 2)` puts two voices on one staff (one part
//! with two [`scores_core::Voice`]s), `{RH LH}` makes a part on several
//! staves (a grand staff). A voice's `name=`/`snm=` name its part, `clef=`
//! (also on `K:`, also bare: `bass`, `alto1`, `treble-8`) sets its staff's
//! clef, `transpose=` the part's transposition and `%%MIDI program` its
//! program. Mid-tune `[K:]`, `[M:]`, `[L:]`, `[Q:]` fields and voice clef
//! changes go into the measure attributes of their voice (or a
//! [`ClefChange`] partway through a measure); `[P:]` is a rehearsal mark.
//!
//! A note without an accidental takes its pitch from the key signature
//! (modes included: `K:Ddor` has none), an earlier accidental on the same
//! letter and octave in the bar, or the note it's tied from.
//!
//! Decorations (both the single-letter shorthands and ABC 2.1 `!name!`
//! forms, see [`marking_from_name`]) map onto articulations, ornaments,
//! fermatas, dynamics (`!p!`, `!mf!`, `!sfz!`, ...), hairpins
//! (`!<(!`/`!crescendo(!` ... `!<)!`), technical marks (`u`/`v` bowings,
//! `!open!`, `!plus!`, `!thumb!`, fingerings `!0!`..`!5!`), `!arpeggio!`
//! and lines (`!8va(!`/`!8vb(!`/`!15ma(!`/`!15mb(!` ... `)`, `!ped!` ...
//! `!ped-up!`, `!-(!`/`!~(!` glissandos), and apply to the next note,
//! chord or rest (a rest only keeps a fermata; its other marks are
//! dropped). In a chord, dynamics/hairpins/chord symbols/technical
//! marks/lines go on the first note only while articulations/ornaments/
//! fermatas go on every note; decorations written *inside* the brackets
//! (`[.C!tenuto!E]`) apply to their own note. Unrecognized `!name!`
//! decorations become `Articulation::Other(name)`. Navigation decorations
//! (`S`, `O`, `!D.C.!`, `!fine!`, `!dacoda!`, ...) are added to the
//! enclosing measure's [`Navigation`] marks (in written order) instead of
//! being per-note. A quoted annotation without a placement prefix
//! (`"Am7"`) is an ABC chord symbol and is parsed with
//! [`ChordSymbol::parse`]; a placed one (`"^text"`, `"_text"`) is a text
//! [`Direction`] where it stands. Slurs (`(`...`)`, `.(` dotted) start at
//! the next note and end at the last one.
//!
//! `w:` lines give the lyrics of the notes (not rests or grace notes) of
//! the music lines since the last `w:` lines, one verse per line: `-`
//! joins syllables, `_` holds the last one over a further note, `*` skips
//! a note, `~` joins words on one note, `|` moves on to the next bar. A
//! leading `1.~` is the verse's label.
//!
//! Bar tokens carry the barline style (`|`, `||`, `|]`, `[|`, `.|`, `[|]`),
//! repeat marks and endings, split the way our model wants them: the style
//! and a `:|` belong to the measure the token closes, while a `|:` and an
//! ending number (`|1`, `:|2`, `[1,2`, `|1-3`) belong to the measure that
//! follows it. A bar token with nothing before it on its line (a tune
//! starting with `|:`) just opens the next measure rather than closing an
//! empty one. ABC has no end-of-ending token, so each ending's extent is
//! inferred (see [`infer_ending_extents`]).
//!
//! A `{...}` grace-note group becomes one grace [`Note`] per inner note
//! (`{/...}` makes them acciaccaturas, with a slash); they don't consume a
//! tuplet slot or absorb a pending decoration (both apply to the following
//! main note instead, matching how they read musically).
//!
//! What the file holds but the model doesn't get (`W:` words, symbol
//! lines, tempo texts' beats, further subtitles and composers, ...) is
//! noted in the [`LossReport`] as it is met.

use crate::accidentals::AccidentalState;
use abc_parser::abc;
use abc_parser::datatypes::writer::ToABC;
use abc_parser::datatypes::{
    Accidental, Annotation, Comment, Decoration, HeaderLine, IgnoredLine, InfoField,
    Length as AbcLength, LyricLine, LyricSymbol, MusicLine, MusicSymbol, Note as AbcNote,
    Rest as AbcRest, Slur as AbcSlur, SymbolAlignment, SymbolLineSymbol, Tie as AbcTie, Tune,
    TuneBody, TuneLine,
};
use scores_core::{
    Arpeggio, Articulation, Barline, BarlineType, ChordSymbol, Clef, ClefChange, CompositeMeter,
    Direction, Duration, Dynamic, Ending, Event, Instrument, KeySignature, LineStyle, LossReport,
    Lyric, Measure, MeasureAttributes, Mode, Navigation, Note, Ornament, Part, Pitch, Placement,
    Rest, Result, Score, ScoresError, Slur, SpanEdge, Spanner, SpannerKind, Step, Syllabic,
    Technical, Tempo, Tie, TimeSignature, TimeSymbol, Transposition, Tuplet, Voice, Wedge,
};
use std::collections::{BTreeMap, HashMap};

pub fn read(data: &[u8], losses: &mut LossReport) -> Result<Score> {
    let text = std::str::from_utf8(data)
        .map_err(|e| ScoresError::Parse(format!("input is not valid utf-8: {e}")))?;

    let mut tunes = Vec::new();
    let mut file_copyright = None;
    for chunk in split_tunes(text) {
        let tune_book = abc::tune_book(&chunk)
            .map_err(|e| ScoresError::Parse(format!("invalid ABC notation: {e}")))?;
        let mut directive = |text: &str| {
            if let Some(copyright) = copyright_directive(text) {
                file_copyright.get_or_insert(copyright);
            }
        };
        for line in &tune_book.comments {
            if let IgnoredLine::Comment(Comment::StylesheetDirective(text)) = line {
                directive(text);
            }
        }
        // Fields before the first tune apply to every tune; none are read.
        if let Some(header) = &tune_book.header {
            for line in &header.lines {
                match line {
                    HeaderLine::Field(..) => losses.note("file header fields, ignored"),
                    HeaderLine::Comment(Comment::StylesheetDirective(text)) => directive(text),
                    HeaderLine::Comment(_) => {}
                }
            }
        }
        tunes.extend(tune_book.tunes);
    }

    let mut pieces = tunes.iter().map(|tune| read_tune(tune, losses));
    let Some(mut score) = pieces.next() else {
        return Err(ScoresError::Parse(
            "no ABC tune found (expected an X: header)".into(),
        ));
    };
    if score.credits.copyright.is_none() {
        score.credits.copyright = file_copyright;
    }
    score.pieces = pieces.collect();
    Ok(score)
}

/// `text` cut before every `X:` line, each piece without its trailing
/// blank lines. `abc_parser` reads a following tune's `X:` as an inline
/// field of the tune before (so a tune book reads as one tune) and rejects
/// the blank line that separates tunes, so each tune is parsed on its own.
fn split_tunes(text: &str) -> Vec<String> {
    let mut chunks: Vec<String> = vec![String::new()];
    let mut in_tune = false;
    for line in text.split_inclusive('\n') {
        if line.starts_with("X:") {
            if in_tune {
                chunks.push(String::new());
            }
            in_tune = true;
        }
        chunks.last_mut().expect("never empty").push_str(line);
    }
    chunks
        .into_iter()
        .map(|chunk| chunk.trim_end().to_string() + "\n")
        .collect()
}

/// The text of a `%%abc-copyright` directive.
fn copyright_directive(text: &str) -> Option<String> {
    let text = text.trim().strip_prefix("abc-copyright")?.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// The voice grouping of a `%%score`/`%%staves` directive.
fn score_directive(text: &str) -> Option<&str> {
    let text = text.trim();
    text.strip_prefix("score")
        .or_else(|| text.strip_prefix("staves"))
        .filter(|rest| rest.starts_with(char::is_whitespace))
}

/// The program of a `%%MIDI program [channel] N` directive (or `I:` field).
fn midi_program(text: &str) -> Option<u8> {
    if !is_midi_program(text) {
        return None;
    }
    text.split_whitespace().last()?.parse().ok()
}

/// Labels a `C:` line may start with to credit someone else than the
/// composer, lowercased, and who they credit.
const CREDIT_LABELS: [(&str, CreditLine); 9] = [
    ("words:", CreditLine::Lyricist),
    ("lyrics:", CreditLine::Lyricist),
    ("text:", CreditLine::Lyricist),
    ("words by ", CreditLine::Lyricist),
    ("lyrics by ", CreditLine::Lyricist),
    ("arr. ", CreditLine::Arranger),
    ("arr.:", CreditLine::Arranger),
    ("arr:", CreditLine::Arranger),
    ("arranged by ", CreditLine::Arranger),
];

#[derive(Clone, Copy)]
enum CreditLine {
    Lyricist,
    Arranger,
}

/// Reads a `C:` line into the composer, or the lyricist or arranger its
/// label names.
fn read_credit_line(value: &str, score: &mut Score, losses: &mut LossReport) {
    if value.is_empty() {
        return;
    }
    let lower = value.to_lowercase();
    for (label, kind) in CREDIT_LABELS {
        if lower.starts_with(label) && lower.len() > label.len() {
            let name = value[label.len()..].trim().to_string();
            let (slot, loss) = match kind {
                CreditLine::Lyricist => (&mut score.credits.lyricist, "extra lyricists"),
                CreditLine::Arranger => (&mut score.credits.arranger, "extra arrangers"),
            };
            if slot.is_none() {
                *slot = Some(name);
            } else {
                losses.note(loss);
            }
            return;
        }
    }
    if score.composer.is_none() {
        score.composer = Some(value.to_string());
    } else {
        losses.note("extra composers");
    }
}

/// A tune's header settings, which its voices start with.
struct Defaults {
    key: KeySignature,
    meter: TimeSignature,
    tempo: Option<Tempo>,
    clef: Clef,
    transposition: Option<Transposition>,
    program: Option<u8>,
}

fn read_tune(tune: &Tune, losses: &mut LossReport) -> Score {
    let mut score = Score::default();
    let mut defaults = Defaults {
        key: KeySignature::default(),
        meter: TimeSignature::default(),
        tempo: None,
        clef: Clef::Treble,
        transposition: None,
        program: None,
    };
    let mut unit_length: Option<f64> = None;
    let mut tempo_text = None;
    let mut titles = 0;
    // `V:` lines, each with the program a `%%MIDI program` after it gives.
    let mut voices: Vec<(String, Option<u8>)> = Vec::new();
    let mut grouping = None;

    for line in &tune.header.lines {
        let (field, value) = match line {
            HeaderLine::Field(InfoField(field, value), _) => (*field, value.trim()),
            HeaderLine::Comment(Comment::StylesheetDirective(text)) => {
                if let Some(copyright) = copyright_directive(text) {
                    score.credits.copyright.get_or_insert(copyright);
                } else if let Some(groups) = score_directive(text) {
                    grouping = Some(groups.to_string());
                } else if let Some(program) = midi_program(text) {
                    match voices.last_mut() {
                        Some((_, voice_program)) => *voice_program = Some(program),
                        None => defaults.program = Some(program),
                    }
                }
                continue;
            }
            HeaderLine::Comment(_) => continue,
        };
        match field {
            'X' => {}
            'T' => {
                titles += 1;
                let title = (!value.is_empty()).then(|| value.to_string());
                match titles {
                    1 => score.title = title,
                    2 => score.credits.subtitle = title,
                    _ => losses.note("subtitles"),
                }
            }
            'C' => read_credit_line(value, &mut score, losses),
            'M' => {
                defaults.meter = parse_meter(value);
                if !meter_is_readable(value) {
                    losses.note("time signatures, read as 4/4");
                }
            }
            'L' => unit_length = Some(parse_unit_length(value)),
            'Q' => {
                let (tempo, text) = read_tempo(value, losses);
                defaults.tempo = tempo.or(defaults.tempo);
                tempo_text = text;
            }
            'K' => {
                if let Some(key) = key_of(value) {
                    defaults.key = key;
                }
                if let Some(clef) = parse_clef(value) {
                    defaults.clef = clef;
                }
                note_octave_shift(value, losses);
                if defaults.transposition.is_none() {
                    defaults.transposition = parse_transpose(value);
                }
            }
            'V' => voices.push((value.to_string(), None)),
            'I' if midi_program(value).is_some() => defaults.program = midi_program(value),
            _ => note_other_field(field, losses),
        }
    }

    let unit_length = unit_length.unwrap_or_else(|| default_unit_length(&defaults.meter));
    let mut state = TuneState::new(unit_length, defaults);
    state.grouping = grouping;
    for (definition, program) in &voices {
        let id = state.define_voice(definition);
        if program.is_some() {
            state.voices.get_mut(&id).expect("just defined").program = *program;
        }
    }
    if let Some(body) = &tune.body {
        state.process_body(body);
    }
    score.parts = state.finish(losses);
    if let Some(text) = tempo_text
        && let Some(measure) = score.parts.first_mut().and_then(|p| p.measures.first_mut())
    {
        measure.directions.insert(
            0,
            Direction {
                position: 0.0,
                text,
                placement: Placement::Above,
                staff: 0,
            },
        );
    }
    score
}

/// Notes a field other than the ones read, in the header or the body.
/// `I:` instructions and `r:` remarks don't matter.
fn note_other_field(field: char, losses: &mut LossReport) {
    match field {
        'I' | 'r' => {}
        'W' => losses.note("words after the tune"),
        _ => losses.note("other information fields"),
    }
}

/// Notes a `K:`/`V:` field's `octave=` shift, which isn't read.
fn note_octave_shift(value: &str, losses: &mut LossReport) {
    if settings(value)
        .1
        .iter()
        .any(|(key, value)| key == "octave" && value != "0")
    {
        losses.note("voice octave shifts");
    }
}

/// A `Q:` field's tempo in quarter notes per minute (its beat, `3/8=60`,
/// counted in) and its quoted text (`"Allegro"`).
fn read_tempo(value: &str, losses: &mut LossReport) -> (Option<Tempo>, Option<String>) {
    let text: Vec<&str> = value.split('"').skip(1).step_by(2).collect();
    let text = text.join(" ").trim().to_string();
    let text = (!text.is_empty()).then_some(text);
    let unquoted: String = value.split('"').step_by(2).collect();
    let unquoted = unquoted.trim();
    let tempo = match unquoted.rsplit_once('=') {
        Some((beat, bpm)) => bpm.trim().parse::<f32>().ok().map(|bpm| {
            let beat = beat.trim();
            let whole_notes: Option<f64> = beat.split_whitespace().map(fraction).sum();
            match whole_notes {
                Some(length) if !beat.is_empty() => Tempo {
                    bpm: bpm * (length * 4.0) as f32,
                },
                _ => {
                    if !beat.is_empty() {
                        losses.note("tempo beats, read as quarters");
                    }
                    Tempo { bpm }
                }
            }
        }),
        None => unquoted.parse().ok().map(|bpm| Tempo { bpm }),
    };
    (tempo, text)
}

/// `3/8` as `0.375`.
fn fraction(text: &str) -> Option<f64> {
    let (num, den) = text.split_once('/')?;
    let num: f64 = num.trim().parse().ok()?;
    let den: f64 = den.trim().parse().ok()?;
    (den > 0.0).then(|| num / den)
}

/// A `K:`/`V:` value's first word (the voice id or key) and its
/// `name=value` settings (values unquoted), split at spaces outside quotes.
fn settings(value: &str) -> (Option<String>, Vec<(String, String)>, Vec<String>) {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    for c in value.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            c => word.push(c),
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    let mut first = None;
    let mut pairs = Vec::new();
    let mut bare = Vec::new();
    for (index, word) in words.into_iter().enumerate() {
        match word.split_once('=') {
            Some((key, value)) => pairs.push((key.to_ascii_lowercase(), value.to_string())),
            None if index == 0 => first = Some(word),
            None => bare.push(word),
        }
    }
    (first, pairs, bare)
}

/// The key a `K:` value names, if it names one (`K:clef=bass` doesn't).
fn key_of(value: &str) -> Option<KeySignature> {
    let first = value.split_whitespace().next()?;
    if first.contains('=') || clef_from_name(first, false).is_some() {
        return None;
    }
    Some(parse_key(value))
}

/// The clef a `K:`/`V:` value sets: `clef=name` or a bare clef name.
fn parse_clef(value: &str) -> Option<Clef> {
    let (first, pairs, bare) = settings(value);
    pairs
        .iter()
        .filter(|(key, _)| key == "clef")
        .find_map(|(_, name)| clef_from_name(name, true))
        .or_else(|| {
            first
                .iter()
                .chain(&bare)
                .find_map(|word| clef_from_name(word, false))
        })
}

/// A clef name (`treble`, `bass3`, `alto1`, `treble-8`; with `letters`,
/// also `G2`, `F`, `C3` and `none`).
fn clef_from_name(name: &str, letters: bool) -> Option<Clef> {
    let lower = name.to_ascii_lowercase();
    let (body, octaves) = [("-8", -1), ("+8", 1), ("-15", -2), ("+15", 2)]
        .iter()
        .find_map(|(suffix, octaves)| lower.strip_suffix(suffix).map(|b| (b, *octaves)))
        .unwrap_or((lower.as_str(), 0));
    let (base, line) = match body.char_indices().last() {
        Some((at, digit @ '1'..='5')) => (&body[..at], digit.to_digit(10)),
        _ => (body, None),
    };
    let base = match base {
        "g" if letters => "treble",
        "f" if letters => "bass",
        "c" if letters => "alto",
        "none" if letters => return Some(Clef::Blank),
        other => other,
    };
    let clef = match (base, line) {
        ("treble", None | Some(2)) => Clef::Treble,
        ("treble", Some(1)) => Clef::FrenchViolin,
        ("bass", None | Some(4)) => Clef::Bass,
        ("bass", Some(3)) => Clef::BaritoneF,
        ("alto", None | Some(3)) => Clef::Alto,
        ("alto", Some(1)) => Clef::Soprano,
        ("alto", Some(2)) => Clef::MezzoSoprano,
        ("alto", Some(4)) | ("tenor", None | Some(4)) => Clef::Tenor,
        ("alto", Some(5)) => Clef::BaritoneC,
        ("perc", None) => Clef::Percussion,
        _ => return None,
    };
    Some(Clef::with_octave_change(clef, octaves))
}

/// A label (`"1."`) at the start of a verse's first syllable (`"1. Hel"`,
/// from `1.~Hel`), and the syllable after it.
fn split_label(text: &str) -> Option<(String, String)> {
    let (head, rest) = text.split_once(' ')?;
    let number = head.strip_suffix('.')?;
    (!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) && !rest.is_empty())
        .then(|| (head.to_string(), rest.to_string()))
}

/// The voices and staves a `%%score` directive groups into parts: `1`
/// a part of its own, `(1 2)` two voices on one staff, `{1 (2 3)}` a part
/// on two staves. Brackets and `|` (which only join barlines) are skipped.
fn parse_grouping(text: &str) -> Vec<Vec<Vec<String>>> {
    let mut tokens = Vec::new();
    let mut word = String::new();
    for c in text.chars() {
        match c {
            '(' | ')' | '{' | '}' | '[' | ']' | '|' => {
                if !word.is_empty() {
                    tokens.push(std::mem::take(&mut word));
                }
                tokens.push(c.to_string());
            }
            c if c.is_whitespace() => {
                if !word.is_empty() {
                    tokens.push(std::mem::take(&mut word));
                }
            }
            c => word.push(c),
        }
    }
    if !word.is_empty() {
        tokens.push(word);
    }
    let mut parts: Vec<Vec<Vec<String>>> = Vec::new();
    let mut brace: Option<Vec<Vec<String>>> = None;
    let mut paren: Option<Vec<String>> = None;
    for token in tokens {
        match token.as_str() {
            "{" => brace = Some(Vec::new()),
            "}" => {
                if let Some(staves) = brace.take().filter(|s| !s.is_empty()) {
                    parts.push(staves);
                }
            }
            "(" => paren = Some(Vec::new()),
            ")" => {
                if let Some(ids) = paren.take().filter(|ids| !ids.is_empty()) {
                    match &mut brace {
                        Some(staves) => staves.push(ids),
                        None => parts.push(vec![ids]),
                    }
                }
            }
            "[" | "]" | "|" => {}
            id => {
                let id = id.trim_start_matches('*').to_string();
                match (&mut paren, &mut brace) {
                    (Some(ids), _) => ids.push(id),
                    (None, Some(staves)) => staves.push(vec![id]),
                    (None, None) => parts.push(vec![vec![id]]),
                }
            }
        }
    }
    parts
}

fn parse_meter(value: &str) -> TimeSignature {
    read_meter(value).unwrap_or_default()
}

/// `C`, `C|`, `6/8` or a composite numerator (`2+3/8`).
fn read_meter(value: &str) -> Option<TimeSignature> {
    let symbol = |mut time: TimeSignature, symbol| {
        time.symbol = symbol;
        Some(time)
    };
    if value.eq_ignore_ascii_case("C") {
        return symbol(TimeSignature::new(4, 4), TimeSymbol::Common);
    }
    if value == "C|" {
        return symbol(TimeSignature::new(2, 2), TimeSymbol::Cut);
    }
    let (num, den) = value.split_once('/')?;
    let beat_type: u8 = den.trim().parse().ok()?;
    let groups: Vec<u8> = num
        .split('+')
        .map(|n| n.trim().parse().ok())
        .collect::<Option<_>>()?;
    match groups.as_slice() {
        [beats] => Some(TimeSignature::new(*beats, beat_type)),
        _ => {
            let groups: Vec<(u8, u8)> = groups.iter().map(|&b| (b, beat_type)).collect();
            CompositeMeter::new(&groups)?.total()
        }
    }
}

/// Whether [`parse_meter`] understands `value` rather than falling back to
/// 4/4 (`M:none`, ...).
fn meter_is_readable(value: &str) -> bool {
    read_meter(value).is_some()
}

fn is_midi_program(text: &str) -> bool {
    text.trim_start()
        .strip_prefix("MIDI")
        .is_some_and(|rest| rest.trim_start().starts_with("program"))
}

/// Converts an `L:` field like `1/8` into a length in quarter notes.
fn parse_unit_length(value: &str) -> f64 {
    if let Some((num, den)) = value.split_once('/') {
        let n: f64 = num.trim().parse().unwrap_or(1.0);
        let d: f64 = den.trim().parse().unwrap_or(8.0);
        return 4.0 * n / d;
    }
    0.5
}

/// Per the ABC standard, the default unit note length is 1/8 unless the
/// meter's ratio is below 3/4, in which case it is 1/16.
fn default_unit_length(time_signature: &TimeSignature) -> f64 {
    let ratio = time_signature.beats as f64 / time_signature.beat_type as f64;
    if ratio < 0.75 { 4.0 / 16.0 } else { 4.0 / 8.0 }
}

/// A `K:`/`V:` field's `transpose=<semitones>` playback modifier, as the
/// nearest interval of that many semitones.
fn parse_transpose(value: &str) -> Option<Transposition> {
    value
        .split_whitespace()
        .find_map(|token| token.strip_prefix("transpose="))
        .and_then(|semitones| semitones.parse::<i8>().ok())
        .filter(|&semitones| semitones != 0)
        .map(Transposition::from_chromatic)
}

fn parse_key(value: &str) -> KeySignature {
    let Some((tonic, mode)) = split_key(value.trim()) else {
        return KeySignature::default();
    };
    let mode = match mode.as_str() {
        "m" | "min" => Mode::Minor,
        "aeo" => Mode::Aeolian,
        "ion" => Mode::Ionian,
        "mix" => Mode::Mixolydian,
        "dor" => Mode::Dorian,
        "phr" => Mode::Phrygian,
        "loc" => Mode::Locrian,
        "lyd" => Mode::Lydian,
        _ => Mode::Major,
    };
    // The key signature is the major key's whose tonic sits the mode's
    // offset below this one on the circle of fifths.
    KeySignature {
        fifths: (major_fifths(&tonic) - mode.tonic_offset()).clamp(-7, 7),
        mode,
    }
}

/// A `K:` value's tonic (`"F#"`) and mode, lowercased and cut to its
/// first three letters (`"dor"`, `""` for none); `None` for no key.
fn split_key(value: &str) -> Option<(String, String)> {
    if value.is_empty() || value.eq_ignore_ascii_case("none") {
        return None;
    }

    let mut chars = value.chars();
    let first = chars.next()?;
    let mut tonic = first.to_ascii_uppercase().to_string();
    let mut rest = chars.as_str();
    if let Some(c) = rest.chars().next()
        && (c == '#' || c == 'b')
    {
        tonic.push(c);
        rest = &rest[1..];
    }

    // The mode is its first word, of which only the first three letters
    // count (`K:Ddorian` = `K:Ddor`); settings like `clef=` aren't one.
    let mode: String = rest
        .split_whitespace()
        .next()
        .filter(|word| !word.contains('='))
        .unwrap_or("")
        .to_ascii_lowercase()
        .chars()
        .take(3)
        .collect();
    Some((tonic, mode))
}

/// The key signature of the major key on `tonic` (`"F#"`, `"Bb"`), which
/// may lie beyond seven sharps or flats.
fn major_fifths(tonic: &str) -> i8 {
    let mut chars = tonic.chars();
    let letter = match chars.next() {
        Some('F') => -1,
        Some('C') => 0,
        Some('G') => 1,
        Some('D') => 2,
        Some('A') => 3,
        Some('E') => 4,
        Some('B') => 5,
        _ => 0,
    };
    match chars.next() {
        Some('#') => letter + 7,
        Some('b') => letter - 7,
        _ => letter,
    }
}

/// Reads the `f32` a parsed [`AbcLength`] wraps via its `Debug` output
/// (`"Length(1.5)"`) since the crate does not expose it directly.
fn length_value(length: &AbcLength) -> f64 {
    let debug = format!("{length:?}");
    debug
        .trim_start_matches("Length(")
        .trim_end_matches(')')
        .parse()
        .unwrap_or(1.0)
}

fn to_step(note: AbcNote) -> Step {
    match note {
        AbcNote::A => Step::A,
        AbcNote::B => Step::B,
        AbcNote::C => Step::C,
        AbcNote::D => Step::D,
        AbcNote::E => Step::E,
        AbcNote::F => Step::F,
        AbcNote::G => Step::G,
    }
}

fn alter_from_accidental(accidental: Accidental) -> i8 {
    match accidental {
        Accidental::Natural => 0,
        Accidental::Sharp => 1,
        Accidental::Flat => -1,
        Accidental::DoubleSharp => 2,
        Accidental::DoubleFlat => -2,
    }
}

/// The tuplet ratio in effect for a run of upcoming notes/rests/chords.
struct TupletContext {
    remaining: u32,
    tuplet: Tuplet,
}

/// The "normal" count of a tuplet's `(p` shorthand, as ABC 2.1 gives
/// it: 3 for 2, 4 and 8, 2 for 3 and 6, and for 5, 7 and 9 3 in compound
/// meter (6/8, 9/8, 12/8) or else 2.
fn default_tuplet_normal(p: u32, meter: TimeSignature) -> u32 {
    let compound = meter.beats.is_multiple_of(3) && meter.beats > 3;
    match p {
        2 | 4 | 8 => 3,
        3 | 6 => 2,
        _ if compound => 3,
        _ => 2,
    }
}

/// A raw ABC bar token (`"|"`, `"|:"`, `":|"`, `"::"`, `"|]"`, `".|"`, ...)
/// plus any ending number written straight after it, split into the part
/// that closes the measure before it (`kind`, `repeat_end`) and the part
/// that opens the measure after it (`repeat_start`, `ending`). ABC (like
/// our model) has only one barline per boundary, not a left/right pair.
struct BarToken {
    kind: BarlineType,
    repeat_end: Option<u32>,
    repeat_start: bool,
    ending: Option<Ending>,
}

fn parse_bar_token(text: &str, ending: Option<&str>) -> BarToken {
    let (dotted, body) = match text.strip_prefix('.') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let kind = match body.trim_matches(':') {
        "" | "|" if dotted => BarlineType::Dotted,
        "" | "|" => BarlineType::Regular,
        "||" => BarlineType::LightLight,
        "|]" => BarlineType::LightHeavy,
        "[|" => BarlineType::HeavyLight,
        "[|]" | "[]" => BarlineType::NoBarline,
        "[" | "]" => BarlineType::Heavy,
        "][" | "]|[" => BarlineType::HeavyHeavy,
        other if other.contains(']') => BarlineType::LightHeavy,
        other if other.matches('|').count() >= 2 => BarlineType::LightLight,
        _ => BarlineType::Regular,
    };
    BarToken {
        kind,
        repeat_end: body.starts_with(':').then_some(2),
        repeat_start: body.ends_with(':'),
        ending: ending.map(ending_start),
    }
}

/// An ending starting here; its extent is filled in afterwards by
/// [`infer_ending_extents`].
fn ending_start(spec: &str) -> Ending {
    Ending {
        numbers: parse_ending_numbers(spec),
        measures: 1,
        closed: false,
    }
}

/// ABC only marks where an ending begins, so each ending's extent is
/// inferred: it runs from its first measure up to and including the first
/// measure that ends with a `:|` (a closed bracket), or failing that, the
/// first one ending with a non-plain barline (`||`, `|]`, ...; an open
/// bracket). The search stops before the next ending or `|:`; if neither
/// kind of measure is found by then, the ending is an open one-measure
/// bracket.
pub(crate) fn infer_ending_extents(measures: &mut [Measure]) {
    for start in 0..measures.len() {
        if measures[start].barline.ending.is_none() {
            continue;
        }
        let mut extent = (1, false);
        for (offset, measure) in measures[start..].iter().enumerate() {
            let barline = &measure.barline;
            if offset > 0 && (barline.ending.is_some() || barline.repeat_start) {
                break;
            }
            if barline.repeat_end.is_some() {
                extent = (offset + 1, true);
                break;
            }
            if barline.kind != BarlineType::Regular {
                extent = (offset + 1, false);
                break;
            }
        }
        let ending = measures[start]
            .barline
            .ending
            .as_mut()
            .expect("checked above");
        ending.measures = extent.0 as u32;
        ending.closed = extent.1;
    }
}

/// Parses a comma-separated ending spec like `"1"`, `"1,2"` or `"1-3"`
/// (a range is expanded into every number it spans).
fn parse_ending_numbers(spec: &str) -> Vec<u8> {
    let mut numbers = Vec::new();
    for part in spec.split(',') {
        let mut bounds = part.split('-').map(|n| n.trim().parse::<u8>());
        match (bounds.next(), bounds.next()) {
            (Some(Ok(start)), Some(Ok(end))) if start <= end => numbers.extend(start..=end),
            (Some(Ok(start)), _) => numbers.push(start),
            _ => {}
        }
    }
    numbers
}

/// What a decoration means in our model.
enum Marking {
    Articulation(Articulation),
    Ornament(Ornament),
    Fermata,
    Dynamic(Dynamic),
    Wedge(Wedge),
    Navigation(Navigation),
    Technical(Technical),
    Arpeggio,
    Spanner(Spanner),
    /// Recognized, but carries nothing we model (e.g. a wavy line's end).
    Ignored,
    /// A `!name!` we don't recognize, kept as `Articulation::Other(name)`.
    Unknown(String),
}

fn marking_from_decoration(decoration: &Decoration) -> Marking {
    match decoration {
        Decoration::Staccato => Marking::Articulation(Articulation::Staccato),
        Decoration::Accent => Marking::Articulation(Articulation::Accent),
        Decoration::UpBow => Marking::Technical(Technical::UpBow),
        Decoration::DownBow => Marking::Technical(Technical::DownBow),
        Decoration::Trill => Marking::Ornament(Ornament::TrillMark),
        Decoration::LowerMordent => Marking::Ornament(Ornament::Mordent),
        Decoration::UpperMordent => Marking::Ornament(Ornament::InvertedMordent),
        Decoration::Roll => Marking::Ornament(Ornament::Other("roll".to_string())),
        Decoration::Fermata => Marking::Fermata,
        Decoration::Coda => Marking::Navigation(Navigation::Coda),
        Decoration::Segno => Marking::Navigation(Navigation::Segno),
        Decoration::Unresolved(name) => marking_from_name(name),
    }
}

/// Maps an ABC 2.1 `!name!` decoration (plus the common abcm2ps extensions
/// `!marcato!`, `!D.C.alfine!`-style jumps, `!/!`..`!////!` tremolos,
/// `!8va(!`-style ottavas and `!-(!`/`!~(!` glissandos).
fn marking_from_name(name: &str) -> Marking {
    if let Some(dynamic) = dynamic_from_name(name) {
        return Marking::Dynamic(dynamic);
    }
    if let Some(spanner) = spanner_from_name(name) {
        return Marking::Spanner(spanner);
    }
    if !name.is_empty()
        && name.bytes().all(|b| b.is_ascii_digit())
        && let Ok(finger) = name.parse()
    {
        return Marking::Technical(Technical::Fingering(finger));
    }
    match name {
        "staccato" => Marking::Articulation(Articulation::Staccato),
        ">" | "accent" | "emphasis" => Marking::Articulation(Articulation::Accent),
        "marcato" => Marking::Articulation(Articulation::StrongAccent),
        "tenuto" => Marking::Articulation(Articulation::Tenuto),
        "wedge" => Marking::Articulation(Articulation::Staccatissimo),
        "breath" => Marking::Articulation(Articulation::BreathMark),
        "slide" => Marking::Articulation(Articulation::Scoop),
        "upbow" => Marking::Technical(Technical::UpBow),
        "downbow" => Marking::Technical(Technical::DownBow),
        "open" => Marking::Technical(Technical::OpenString),
        "plus" | "+" => Marking::Technical(Technical::Stopped),
        "thumb" => Marking::Technical(Technical::Fingering(0)),
        "arpeggio" => Marking::Arpeggio,
        "trill" => Marking::Ornament(Ornament::TrillMark),
        "trill(" => Marking::Ornament(Ornament::WavyLine),
        "trill)" => Marking::Ignored,
        "lowermordent" | "mordent" => Marking::Ornament(Ornament::Mordent),
        "uppermordent" | "pralltriller" => Marking::Ornament(Ornament::InvertedMordent),
        "roll" => Marking::Ornament(Ornament::Other("roll".to_string())),
        "turn" => Marking::Ornament(Ornament::Turn),
        "invertedturn" => Marking::Ornament(Ornament::InvertedTurn),
        "/" | "//" | "///" | "////" => Marking::Ornament(Ornament::Tremolo(name.len() as u8)),
        "fermata" | "invertedfermata" => Marking::Fermata,
        "crescendo(" | "<(" => Marking::Wedge(Wedge::CrescendoStart),
        "diminuendo(" | ">(" => Marking::Wedge(Wedge::DiminuendoStart),
        "crescendo)" | "<)" | "diminuendo)" | ">)" => Marking::Wedge(Wedge::Stop),
        "segno" => Marking::Navigation(Navigation::Segno),
        "coda" => Marking::Navigation(Navigation::Coda),
        "D.C." | "dacapo" => Marking::Navigation(Navigation::DaCapo),
        "D.C.alfine" => Marking::Navigation(Navigation::DaCapoAlFine),
        "D.C.alcoda" => Marking::Navigation(Navigation::DaCapoAlCoda),
        "D.S." => Marking::Navigation(Navigation::DalSegno),
        "D.S.alfine" => Marking::Navigation(Navigation::DalSegnoAlFine),
        "D.S.alcoda" => Marking::Navigation(Navigation::DalSegnoAlCoda),
        "fine" => Marking::Navigation(Navigation::Fine),
        "dacoda" => Marking::Navigation(Navigation::ToCoda),
        other => Marking::Unknown(other.to_string()),
    }
}

/// The line end a decoration name spells: `8va(`/`8va)` and the other
/// ottavas, `ped`/`ped-up`, `-(`/`-)` and wavy `~(`/`~)` glissandos -
/// [`crate::spanner_name`] in reverse.
fn spanner_from_name(name: &str) -> Option<Spanner> {
    let (body, edge) = match name {
        "ped" => return Some(Spanner::start(SpannerKind::Pedal { line: false })),
        "ped-up" => return Some(Spanner::stop(SpannerKind::Pedal { line: false })),
        _ => match name.strip_suffix('(') {
            Some(body) => (body, SpanEdge::Start),
            None => (name.strip_suffix(')')?, SpanEdge::Stop),
        },
    };
    let kind = match body {
        "8va" => SpannerKind::Ottava(1),
        "8vb" => SpannerKind::Ottava(-1),
        "15ma" => SpannerKind::Ottava(2),
        "15mb" => SpannerKind::Ottava(-2),
        "-" => SpannerKind::Glissando { wavy: false },
        "~" => SpannerKind::Glissando { wavy: true },
        _ => return None,
    };
    Some(Spanner { kind, edge })
}

/// The dynamic a decoration name spells (`"mf"` -> [`Dynamic::Mf`]), for
/// every named variant of our model - [`crate::dynamic_name`] in reverse.
fn dynamic_from_name(name: &str) -> Option<Dynamic> {
    crate::DYNAMICS
        .iter()
        .find(|(_, n)| *n == name)
        .map(|(d, _)| d.clone())
}

/// An annotation's placement prefix (if any) and text. `abc_parser` keeps
/// both private, so they're recovered from its ABC form.
fn annotation_parts(annotation: &Annotation) -> (Option<char>, String) {
    let text = annotation.to_abc();
    let inner = text
        .strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .unwrap_or(&text);
    match inner.chars().next() {
        Some(c @ ('^' | '_' | '<' | '>' | '@')) => (Some(c), inner[1..].to_string()),
        _ => (None, inner.to_string()),
    }
}

/// Decorations/chord symbols seen but not yet attached to a note, chord or
/// rest.
#[derive(Default)]
struct PendingMarks {
    articulations: Vec<Articulation>,
    ornaments: Vec<Ornament>,
    fermata: bool,
    dynamic: Option<Dynamic>,
    wedge: Option<Wedge>,
    chord_symbol: Option<ChordSymbol>,
    technical: Vec<Technical>,
    arpeggio: bool,
    spanners: Vec<Spanner>,
}

impl PendingMarks {
    /// Records `marking`, handing a navigation mark back to the caller since
    /// it belongs to the measure rather than to a note.
    fn add(&mut self, marking: Marking) -> Option<Navigation> {
        match marking {
            Marking::Articulation(a) => self.articulations.push(a),
            // Kept as written, and written back the same way.
            Marking::Unknown(name) => self.articulations.push(Articulation::Other(name)),
            Marking::Ornament(o) => self.ornaments.push(o),
            Marking::Fermata => self.fermata = true,
            Marking::Dynamic(d) => self.dynamic = Some(d),
            Marking::Wedge(w) => self.wedge = Some(w),
            Marking::Technical(t) => self.technical.push(t),
            Marking::Arpeggio => self.arpeggio = true,
            Marking::Spanner(s) => self.spanners.push(s),
            Marking::Navigation(n) => return Some(n),
            Marking::Ignored => {}
        }
        None
    }

    /// Notes the marks a rest can't carry (it keeps its fermata and chord
    /// symbol).
    fn note_dropped_on_rest(&self, losses: &mut LossReport) {
        losses.note_n("articulations on rests", self.articulations.len());
        losses.note_n("ornaments on rests", self.ornaments.len());
        losses.note_n("dynamics on rests", usize::from(self.dynamic.is_some()));
        losses.note_n("hairpins on rests", usize::from(self.wedge.is_some()));
        losses.note_n("technical marks on rests", self.technical.len());
        losses.note_n("arpeggios on rests", usize::from(self.arpeggio));
        losses.note_n("lines on rests", self.spanners.len());
    }

    /// Attaches the per-note marks (articulations/ornaments/fermata) to
    /// `note`, plus - if `first` - the ones a chord carries only once.
    fn apply(&self, note: &mut Note, first: bool) {
        note.articulations
            .extend(self.articulations.iter().cloned());
        note.ornaments.extend(self.ornaments.iter().cloned());
        note.fermata |= self.fermata;
        if first {
            if self.dynamic.is_some() {
                note.dynamic.clone_from(&self.dynamic);
            }
            if self.wedge.is_some() {
                note.wedge = self.wedge;
            }
            if self.chord_symbol.is_some() {
                note.chord_symbol.clone_from(&self.chord_symbol);
            }
            note.technical.extend(self.technical.iter().cloned());
            if self.arpeggio {
                note.arpeggio = Some(Arpeggio::Plain);
            }
            note.spanners.extend(self.spanners.iter().cloned());
        }
    }
}

/// A voice's own bar-by-bar event stream, tracked independently of the
/// other voices until [`TuneState::finish`] groups them into parts.
#[derive(Default)]
struct RawMeasure {
    number: u32,
    events: Vec<Event>,
    barline: Barline,
    navigation: Vec<Navigation>,
    /// Changes at the measure's start; the clef is the voice's staff's.
    attributes: MeasureAttributes,
    /// On the voice's staff, numbered 0 until the part is put together.
    clef_changes: Vec<ClefChange>,
    directions: Vec<Direction>,
    rehearsal_mark: Option<String>,
}

struct VoiceState {
    measures: Vec<RawMeasure>,
    current: Vec<Event>,
    measure_number: u32,
    /// A `|:` before the measure currently being filled.
    start_repeat: bool,
    /// An ending bracket starting at the measure currently being filled.
    start_ending: Option<Ending>,
    pending_tie: bool,
    tuplet: Option<TupletContext>,
    pending: PendingMarks,
    pending_navigation: Vec<Navigation>,
    /// A slur (`(`, or dotted `.(`) starting at the next note.
    pending_slur: Option<LineStyle>,
    accidentals: AccidentalState,
    /// The alterations of notes whose tie is still open, by letter and
    /// octave: a note tied into keeps it, even past a barline.
    tied_alters: HashMap<(Step, i8), i8>,
    /// The voice's key, meter, tempo and clef so far, to tell a change
    /// from a restatement.
    key: KeySignature,
    meter: TimeSignature,
    tempo: Option<Tempo>,
    clef: Clef,
    name: Option<String>,
    short_name: Option<String>,
    transposition: Option<Transposition>,
    program: Option<u8>,
    /// The notes (measure and event index) of the music lines since the
    /// last `w:` lines, which the next `w:` lines are sung to.
    lyric_slots: Vec<(usize, usize)>,
    /// The `w:` lines read since then: the next one's verse is one more.
    lyric_lines: u8,
    losses: LossReport,
}

/// A voice's measures and settings, once read.
struct ReadVoice {
    measures: Vec<RawMeasure>,
    name: Option<String>,
    short_name: Option<String>,
    transposition: Option<Transposition>,
    program: Option<u8>,
}

impl VoiceState {
    fn new(defaults: &Defaults) -> Self {
        let first = RawMeasure {
            attributes: MeasureAttributes {
                time_signature: Some(defaults.meter),
                key_signature: Some(defaults.key),
                clef: Some(defaults.clef),
                tempo: defaults.tempo,
                lower_clefs: Vec::new(),
            },
            ..RawMeasure::default()
        };
        Self {
            measures: vec![first],
            current: Vec::new(),
            measure_number: 1,
            start_repeat: false,
            start_ending: None,
            pending_tie: false,
            tuplet: None,
            pending: PendingMarks::default(),
            pending_navigation: Vec::new(),
            pending_slur: None,
            accidentals: AccidentalState::new(defaults.key.fifths),
            tied_alters: HashMap::new(),
            key: defaults.key,
            meter: defaults.meter,
            tempo: defaults.tempo,
            clef: defaults.clef,
            name: None,
            short_name: None,
            transposition: None,
            program: None,
            lyric_slots: Vec::new(),
            lyric_lines: 0,
            losses: LossReport::new(),
        }
    }

    /// Whether nothing has been written in this voice yet.
    fn is_untouched(&self) -> bool {
        self.measures.len() == 1 && self.current.is_empty()
    }

    /// How far into the current measure the voice is, in quarter notes.
    fn offset(&self) -> f64 {
        self.current
            .iter()
            .filter(|e| !e.is_grace())
            .map(|e| e.duration().quarter_length())
            .sum()
    }

    /// The measure being filled.
    fn measure(&mut self) -> &mut RawMeasure {
        self.measures.last_mut().expect("at least one measure")
    }

    /// The current measure's attributes, for a change at its start;
    /// one partway through it is moved there.
    fn attributes(&mut self) -> &mut MeasureAttributes {
        if self.offset() > 0.0 {
            self.losses
                .note("key, meter and tempo changes within a measure, moved to its start");
        }
        &mut self.measure().attributes
    }

    fn set_key(&mut self, key: KeySignature) {
        if key != self.key {
            self.attributes().key_signature = Some(key);
        }
        self.key = key;
        self.accidentals.set_key(key.fifths);
    }

    fn set_meter(&mut self, meter: TimeSignature) {
        if meter != self.meter {
            self.attributes().time_signature = Some(meter);
        }
        self.meter = meter;
    }

    fn set_tempo(&mut self, tempo: Tempo) {
        if Some(tempo) != self.tempo {
            self.attributes().tempo = Some(tempo);
        }
        self.tempo = Some(tempo);
    }

    /// A clef from here on: at the measure's start or partway through.
    fn set_clef(&mut self, clef: Clef) {
        if self.is_untouched() {
            self.measure().attributes.clef = Some(clef);
        } else if clef != self.clef {
            let position = self.offset();
            if position > 0.0 {
                self.measure().clef_changes.push(ClefChange {
                    position,
                    clef,
                    staff: 0,
                });
            } else {
                self.measure().attributes.clef = Some(clef);
            }
        }
        self.clef = clef;
    }

    fn add_direction(&mut self, text: String, placement: Placement) {
        let position = self.offset();
        self.measure().directions.push(Direction {
            position,
            text,
            placement,
            staff: 0,
        });
    }

    fn decoration(&mut self, decoration: &Decoration) {
        let marking = marking_from_decoration(decoration);
        if let Some(navigation) = self.pending.add(marking) {
            self.pending_navigation.push(navigation);
        }
    }

    fn push_event(&mut self, mut event: Event) {
        if let Some(ctx) = &mut self.tuplet {
            match &mut event {
                Event::Note(n) => n.duration.tuplet = Some(ctx.tuplet),
                Event::Rest(r) => r.duration.tuplet = Some(ctx.tuplet),
                Event::Chord(notes) => {
                    for n in notes.iter_mut() {
                        n.duration.tuplet = Some(ctx.tuplet);
                    }
                }
            }
            ctx.remaining -= 1;
            if ctx.remaining == 0 {
                self.tuplet = None;
            }
        }
        let marks = std::mem::take(&mut self.pending);
        match &mut event {
            Event::Note(n) => marks.apply(n, true),
            Event::Chord(notes) => {
                for (i, n) in notes.iter_mut().enumerate() {
                    marks.apply(n, i == 0);
                }
            }
            Event::Rest(r) => {
                marks.note_dropped_on_rest(&mut self.losses);
                r.fermata = marks.fermata;
                r.chord_symbol = marks.chord_symbol;
            }
        }
        if let Some(first) = event.notes_mut().first_mut() {
            if let Some(style) = self.pending_slur.take() {
                first.slur = Slur::from_flags(true, first.slur.stops());
                first.slur_style = style;
            }
            if self.lyric_lines > 0 {
                self.lyric_slots.clear();
                self.lyric_lines = 0;
            }
            self.lyric_slots
                .push((self.measures.len() - 1, self.current.len()));
        }
        self.current.push(event);
    }

    /// A slur's end, on the last note so far.
    fn end_slur(&mut self) {
        let last = self
            .current
            .iter_mut()
            .rev()
            .find_map(|e| e.notes_mut().first_mut());
        if let Some(note) = last {
            note.slur = Slur::from_flags(note.slur.starts(), true);
        }
    }

    /// A grace note within a `{...}` group borrows no time and, unlike a
    /// regular note, doesn't consume a tuplet slot or a pending decoration
    /// (both are left for the main note that follows).
    fn push_grace_note(&mut self, mut note: Note) {
        note.grace = true;
        self.current.push(Event::Note(note));
    }

    /// The (first) note of the event at `slot`.
    fn slot_note(&mut self, (measure, event): (usize, usize)) -> Option<&mut Note> {
        let events = if measure + 1 == self.measures.len() {
            &mut self.current
        } else {
            &mut self.measures.get_mut(measure)?.events
        };
        events.get_mut(event)?.notes_mut().first_mut()
    }

    /// The syllable of `verse` last put on the note at `slot`.
    fn slot_lyric(&mut self, slot: (usize, usize), verse: u8) -> Option<&mut Lyric> {
        self.slot_note(slot)?
            .lyrics
            .iter_mut()
            .rev()
            .find(|l| l.verse == verse)
    }

    /// Puts a `w:` line's syllables on the notes since the last `w:` lines.
    fn read_lyrics(&mut self, line: &LyricLine) {
        let verse = self.lyric_lines.saturating_add(1);
        self.lyric_lines = verse;
        let slots = self.lyric_slots.clone();
        let mut next = 0;
        // The last syllable's note, and whether the word before it went on.
        let mut last: Option<((usize, usize), bool)> = None;
        let mut first_slot = None;
        let mut last_measure: Option<usize> = None;
        let mut continues = false;
        let mut after_syllable = false;
        let mut join = false;
        // Joiners (`\-`) before a syllable, not after one.
        let mut prefix = String::new();
        let mut unplaced = 0;
        let skip = |next: &mut usize, last_measure: &mut Option<usize>| {
            if let Some(slot) = slots.get(*next) {
                *last_measure = Some(slot.0);
            }
            *next += 1;
        };
        for symbol in &line.symbols {
            match symbol {
                LyricSymbol::Syllable(text) => {
                    if join && let Some((slot, _)) = last {
                        if let Some(lyric) = self.slot_lyric(slot, verse) {
                            lyric.text.push_str(text);
                        }
                        join = false;
                        after_syllable = true;
                        continue;
                    }
                    join = false;
                    let Some(&slot) = slots.get(next) else {
                        unplaced += 1;
                        continue;
                    };
                    let mut lyric = Lyric::new(verse, std::mem::take(&mut prefix) + text);
                    lyric.syllabic = Syllabic::after(continues, false);
                    if let Some(note) = self.slot_note(slot) {
                        note.lyrics.push(lyric);
                    }
                    first_slot.get_or_insert(slot);
                    last = Some((slot, continues));
                    continues = false;
                    after_syllable = true;
                    skip(&mut next, &mut last_measure);
                }
                LyricSymbol::SymbolAlignment(SymbolAlignment::Break) => {
                    if after_syllable && let Some((slot, before)) = last {
                        if let Some(lyric) = self.slot_lyric(slot, verse) {
                            lyric.syllabic = Syllabic::after(before, true);
                        }
                        continues = true;
                        after_syllable = false;
                    } else {
                        skip(&mut next, &mut last_measure);
                    }
                }
                LyricSymbol::SymbolAlignment(SymbolAlignment::Extend) => {
                    if let Some((slot, _)) = last
                        && let Some(lyric) = self.slot_lyric(slot, verse)
                    {
                        lyric.extend = true;
                    }
                    after_syllable = false;
                    skip(&mut next, &mut last_measure);
                }
                LyricSymbol::SymbolAlignment(SymbolAlignment::Skip) => {
                    after_syllable = false;
                    skip(&mut next, &mut last_measure);
                }
                LyricSymbol::SymbolAlignment(
                    alignment @ (SymbolAlignment::Space | SymbolAlignment::Hyphen),
                ) => {
                    let joiner = if *alignment == SymbolAlignment::Space {
                        ' '
                    } else {
                        '-'
                    };
                    match last {
                        Some((slot, _)) if after_syllable => {
                            if let Some(lyric) = self.slot_lyric(slot, verse) {
                                lyric.text.push(joiner);
                            }
                            join = true;
                        }
                        _ => prefix.push(joiner),
                    }
                }
                LyricSymbol::SymbolAlignment(SymbolAlignment::Bar) => {
                    after_syllable = false;
                    if let Some(measure) = last_measure {
                        while slots.get(next).is_some_and(|s| s.0 <= measure) {
                            next += 1;
                        }
                    }
                }
                LyricSymbol::Space(_) => join = false,
            }
        }
        if let Some(slot) = first_slot
            && let Some(lyric) = self.slot_lyric(slot, verse)
            && let Some((label, text)) = split_label(&lyric.text)
        {
            lyric.label = Some(label);
            lyric.text = text;
        }
        self.losses.note_n("lyrics without a note", unplaced);
    }

    fn bar(&mut self, text: &str, ending: Option<&str>, at_line_start: bool) {
        self.accidentals.new_bar();
        let token = parse_bar_token(text, ending);
        // A bar token with no music before it (`|:` opening a tune or a
        // line) only opens the next measure. A plain `|` only counts as
        // such at a line start, so our writer's `[V:2] |` (an empty
        // measure in voice 2) still closes one.
        let opens_something = token.repeat_start || token.ending.is_some();
        let leading = self.current.is_empty()
            && token.repeat_end.is_none()
            && (at_line_start || (self.measures.len() == 1 && opens_something));
        if leading {
            self.start_repeat |= token.repeat_start;
            if token.ending.is_some() {
                self.start_ending = token.ending;
            }
            return;
        }

        let events = std::mem::take(&mut self.current);
        let navigation = std::mem::take(&mut self.pending_navigation);
        let barline = Barline {
            kind: token.kind,
            repeat_start: std::mem::take(&mut self.start_repeat),
            repeat_end: token.repeat_end,
            ending: self.start_ending.take(),
        };
        let number = self.measure_number;
        let measure = self.measure();
        measure.events = events;
        measure.number = number;
        measure.barline = barline;
        measure.navigation = navigation;
        self.start_repeat = token.repeat_start;
        self.start_ending = token.ending;
        self.measure_number += 1;
        self.measures.push(RawMeasure::default());
    }

    fn finish(mut self, losses: &mut LossReport) -> ReadVoice {
        losses.merge(&self.losses);
        let last = self.measures.last().expect("at least one measure");
        let empty = last.directions.is_empty() && last.rehearsal_mark.is_none();
        if self.current.is_empty() && self.pending_navigation.is_empty() && empty {
            self.measures.pop();
        } else {
            let measure = self.measures.last_mut().expect("at least one measure");
            measure.events = self.current;
            measure.number = self.measure_number;
            measure.navigation = self.pending_navigation;
            measure.barline.repeat_start = self.start_repeat;
            measure.barline.ending = self.start_ending;
        }
        ReadVoice {
            measures: self.measures,
            name: self.name,
            short_name: self.short_name,
            transposition: self.transposition,
            program: self.program,
        }
    }
}

struct TuneState {
    unit_length: f64,
    voices: HashMap<String, VoiceState>,
    /// Voice ids in the order they were first met.
    order: Vec<String>,
    current: Option<String>,
    /// Nothing but whitespace/comments seen yet on the current music line.
    at_line_start: bool,
    /// What a voice first met from here on starts with: the header's
    /// settings, the key following the last `[K:]`.
    defaults: Defaults,
    /// A `%%score` directive's grouping of the voices into parts.
    grouping: Option<String>,
    losses: LossReport,
}

impl TuneState {
    fn new(unit_length: f64, defaults: Defaults) -> Self {
        Self {
            unit_length,
            voices: HashMap::new(),
            order: Vec::new(),
            current: None,
            at_line_start: true,
            defaults,
            grouping: None,
            losses: LossReport::new(),
        }
    }

    fn add_voice(&mut self, id: &str) {
        if !self.voices.contains_key(id) {
            self.voices
                .insert(id.to_string(), VoiceState::new(&self.defaults));
            self.order.push(id.to_string());
        }
    }

    /// The voice music goes into: the last one switched to, or the first.
    fn voice(&mut self) -> &mut VoiceState {
        if self.current.is_none() {
            let id = self.order.first().cloned().unwrap_or_else(|| "1".into());
            self.add_voice(&id);
            self.current = Some(id);
        }
        let id = self.current.as_ref().expect("just set");
        self.voices.get_mut(id).expect("added when switched to")
    }

    /// Reads a `V:` field's id and settings, returning the id.
    fn define_voice(&mut self, value: &str) -> String {
        let (id, pairs, _) = settings(value);
        let id = id.unwrap_or_else(|| "1".to_string());
        self.add_voice(&id);
        note_octave_shift(value, &mut self.losses);
        let clef = parse_clef(value);
        let voice = self.voices.get_mut(&id).expect("just added");
        for (key, value) in pairs {
            match key.as_str() {
                "name" | "nm" => voice.name = Some(value),
                "subname" | "snm" | "sname" => voice.short_name = Some(value),
                "transpose" => {
                    if let Some(t) = parse_transpose(&format!("transpose={value}")) {
                        voice.transposition = Some(t);
                    }
                }
                _ => {}
            }
        }
        if let Some(clef) = clef {
            voice.set_clef(clef);
        }
        id
    }

    fn process_body(&mut self, body: &TuneBody) {
        for line in &body.lines {
            match line {
                TuneLine::Music(MusicLine { symbols }) => {
                    self.at_line_start = true;
                    self.process_symbols(symbols);
                }
                TuneLine::Lyric(lyrics) => self.voice().read_lyrics(lyrics),
                TuneLine::Symbol(line) => {
                    let marks = line
                        .symbols
                        .iter()
                        .filter(|symbol| {
                            matches!(
                                symbol,
                                SymbolLineSymbol::Annotation(_) | SymbolLineSymbol::Decoration(_)
                            )
                        })
                        .count();
                    self.losses.note_n("symbol-line decorations", marks);
                }
                TuneLine::Comment(Comment::StylesheetDirective(text)) => {
                    if let Some(groups) = score_directive(text) {
                        self.grouping = Some(groups.to_string());
                    } else if let Some(program) = midi_program(text) {
                        self.voice().program = Some(program);
                    }
                }
                TuneLine::Comment(_) => {}
            }
        }
    }

    /// A field in the body: `[K:]`, `[M:]`, `[L:]`, `[Q:]`, `[P:]`, ... (`V:`
    /// aside).
    fn field(&mut self, field: char, value: &str) {
        let value = value.trim();
        match field {
            'K' => {
                if let Some(key) = key_of(value) {
                    self.defaults.key = key;
                    self.voice().set_key(key);
                }
                if let Some(clef) = parse_clef(value) {
                    self.voice().set_clef(clef);
                }
                note_octave_shift(value, &mut self.losses);
            }
            'M' => {
                if !meter_is_readable(value) {
                    self.losses.note("time signatures, read as 4/4");
                }
                self.voice().set_meter(parse_meter(value));
            }
            'L' => self.unit_length = parse_unit_length(value),
            'Q' => {
                let (tempo, text) = read_tempo(value, &mut self.losses);
                if let Some(tempo) = tempo {
                    self.voice().set_tempo(tempo);
                }
                if let Some(text) = text {
                    self.voice().add_direction(text, Placement::Above);
                }
            }
            'P' if !value.is_empty() => {
                self.voice().measure().rehearsal_mark = Some(value.to_string())
            }
            'T' => self.losses.note("section titles"),
            'I' if midi_program(value).is_some() => self.voice().program = midi_program(value),
            _ => note_other_field(field, &mut self.losses),
        }
    }

    fn process_symbols(&mut self, symbols: &[MusicSymbol]) {
        for symbol in symbols {
            self.process_symbol(symbol);
        }
    }

    /// The measure length the voice's meter gives, in quarter notes.
    fn measure_length(&mut self) -> f64 {
        let meter = self.voice().meter;
        meter.beats as f64 * 4.0 / meter.beat_type as f64
    }

    fn process_symbol(&mut self, symbol: &MusicSymbol) {
        let at_line_start = self.at_line_start;
        if !matches!(symbol, MusicSymbol::Space(_) | MusicSymbol::Comment(_)) {
            self.at_line_start = false;
        }
        match symbol {
            MusicSymbol::Note {
                accidental,
                note,
                octave,
                length,
                tie,
            } => {
                let length_mult = length.as_ref().map(length_value).unwrap_or(1.0);
                let unit_length = self.unit_length;
                let n = self.voice().build_note(
                    *accidental,
                    *note,
                    *octave,
                    length_mult,
                    *tie,
                    unit_length,
                );
                self.voice().push_event(Event::Note(n));
            }
            MusicSymbol::Chord { notes, length, tie } => {
                let outer_mult = length.as_ref().map(length_value).unwrap_or(1.0);
                let unit_length = self.unit_length;
                let mut built = Vec::new();
                // Decorations inside the brackets apply to the next inner note.
                let mut inner_marks = PendingMarks::default();
                for inner in notes {
                    match inner {
                        MusicSymbol::Note {
                            accidental,
                            note,
                            octave,
                            length: inner_length,
                            tie: inner_tie,
                        } => {
                            let inner_mult = inner_length.as_ref().map(length_value).unwrap_or(1.0);
                            let mut n = self.voice().build_note(
                                *accidental,
                                *note,
                                *octave,
                                inner_mult * outer_mult,
                                inner_tie.or(*tie),
                                unit_length,
                            );
                            std::mem::take(&mut inner_marks).apply(&mut n, true);
                            built.push(n);
                        }
                        MusicSymbol::Decoration(decoration) => {
                            let marking = marking_from_decoration(decoration);
                            if let Some(navigation) = inner_marks.add(marking) {
                                self.voice().pending_navigation.push(navigation);
                            }
                        }
                        MusicSymbol::Annotation(annotation) => self.annotation(annotation),
                        _ => {}
                    }
                }
                self.voice().push_event(Event::Chord(built));
            }
            MusicSymbol::Rest(rest) => {
                let measure_length = self.measure_length();
                let unit_length = self.unit_length;
                let duration = rest_duration(rest, unit_length, measure_length, &mut self.losses);
                // `Z4` is a whole-measure rest in each of four measures.
                let bars = match rest {
                    AbcRest::Measure(Some(len)) | AbcRest::MeasureHidden(Some(len)) => {
                        length_value(len).round().max(1.0) as usize
                    }
                    _ => 1,
                };
                for bar in 0..bars {
                    if bar > 0 {
                        self.voice().bar("|", None, false);
                    }
                    self.voice().push_event(Event::Rest(Rest::new(duration)));
                }
            }
            MusicSymbol::Bar(text, ending) => {
                self.voice().bar(text, ending.as_deref(), at_line_start)
            }
            MusicSymbol::Ending(spec) => self.voice().start_ending = Some(ending_start(spec)),
            MusicSymbol::Tuplet { p, q, r } => {
                let meter = self.voice().meter;
                let normal = q.unwrap_or_else(|| default_tuplet_normal(*p, meter));
                let count = r.unwrap_or(*p);
                self.voice().tuplet = Some(TupletContext {
                    remaining: count,
                    tuplet: Tuplet {
                        actual: *p as u8,
                        normal: normal as u8,
                    },
                });
            }
            MusicSymbol::BrokenRhythm {
                rhythm,
                before,
                after,
            } => {
                let before_start = self.voice().current.len();
                self.process_symbols(before);
                let before_end = self.voice().current.len();

                let after_start = self.voice().current.len();
                self.process_symbols(after);
                let after_end = self.voice().current.len();

                let n = (rhythm.len().clamp(1, 3)) as i32;
                let long_mult = 2.0 - 0.5f64.powi(n);
                let short_mult = 0.5f64.powi(n);
                let (first_mult, second_mult) = if rhythm.starts_with('>') {
                    (long_mult, short_mult)
                } else {
                    (short_mult, long_mult)
                };

                let voice = self.voice();
                for event in &mut voice.current[before_start..before_end] {
                    scale_event_duration(event, first_mult);
                }
                for event in &mut voice.current[after_start..after_end] {
                    scale_event_duration(event, second_mult);
                }
            }
            MusicSymbol::Decoration(decoration) => self.voice().decoration(decoration),
            MusicSymbol::Annotation(annotation) => self.annotation(annotation),
            MusicSymbol::InlineField(InfoField(field, value), _) if *field == 'V' => {
                let id = self.define_voice(value);
                self.current = Some(id);
            }
            MusicSymbol::InlineField(InfoField(field, value), _) => self.field(*field, value),
            MusicSymbol::Slur(AbcSlur::Begin) => self.voice().pending_slur = Some(LineStyle::Solid),
            MusicSymbol::Slur(AbcSlur::BeginDotted) => {
                self.voice().pending_slur = Some(LineStyle::Dotted)
            }
            MusicSymbol::Slur(AbcSlur::End) => self.voice().end_slur(),
            MusicSymbol::GraceNotes {
                acciaccatura,
                notes,
            } => {
                for inner in notes {
                    if matches!(
                        inner,
                        MusicSymbol::Decoration(_) | MusicSymbol::Annotation(_)
                    ) {
                        self.losses.note("marks on grace notes");
                    }
                    if let MusicSymbol::Note {
                        accidental,
                        note,
                        octave,
                        length,
                        tie,
                    } = inner
                    {
                        let length_mult = length.as_ref().map(length_value).unwrap_or(1.0);
                        let unit_length = self.unit_length;
                        let mut n = self.voice().build_note(
                            *accidental,
                            *note,
                            *octave,
                            length_mult,
                            *tie,
                            unit_length,
                        );
                        n.grace_slash = acciaccatura.is_some();
                        self.voice().push_grace_note(n);
                    }
                }
            }
            // Beams, spacers and reserved characters are layout.
            MusicSymbol::Beam(_)
            | MusicSymbol::Comment(_)
            | MusicSymbol::Spacer
            | MusicSymbol::Space(_)
            | MusicSymbol::Reserved(_) => {}
        }
    }

    /// A quoted annotation: a chord symbol for the next note, or (placed)
    /// a text direction here.
    fn annotation(&mut self, annotation: &Annotation) {
        let (placement, text) = annotation_parts(annotation);
        match placement {
            None => match ChordSymbol::parse(&text) {
                Some(symbol) => self.voice().pending.chord_symbol = Some(symbol),
                None => self.losses.note("unreadable chord symbols"),
            },
            Some(prefix) => {
                let placement = if prefix == '_' {
                    Placement::Below
                } else {
                    Placement::Above
                };
                self.voice().add_direction(text, placement);
            }
        }
    }

    /// Groups the voices into parts (see [`parse_grouping`]; a voice it
    /// doesn't name is a part of its own) and merges each part's voices'
    /// measures by index. Measure-wide marks (barlines, navigation, key,
    /// meter, tempo) are the part's first voice's; each staff's clefs its
    /// first voice's. A rehearsal mark any voice sets goes to every part.
    fn finish(self, losses: &mut LossReport) -> Vec<Part> {
        losses.merge(&self.losses);
        let mut groups = self
            .grouping
            .as_deref()
            .map(parse_grouping)
            .unwrap_or_default();
        let named: Vec<String> = groups.iter().flatten().flatten().cloned().collect();
        for id in &self.order {
            if !named.contains(id) {
                groups.push(vec![vec![id.clone()]]);
            }
        }
        let mut voices: HashMap<String, ReadVoice> = self
            .voices
            .into_iter()
            .map(|(id, v)| (id, v.finish(losses)))
            .collect();

        let mut rehearsal_marks: BTreeMap<usize, String> = BTreeMap::new();
        for id in &self.order {
            for (index, measure) in voices[id].measures.iter().enumerate() {
                if let Some(mark) = &measure.rehearsal_mark {
                    rehearsal_marks.entry(index).or_insert_with(|| mark.clone());
                }
            }
        }

        let mut parts = Vec::new();
        for group in groups {
            // Each staff's voices that have music, in order.
            let staves: Vec<Vec<ReadVoice>> = group
                .into_iter()
                .map(|ids| {
                    ids.iter()
                        .filter_map(|id| voices.remove(id))
                        .filter(|v| !v.measures.is_empty())
                        .collect::<Vec<_>>()
                })
                .filter(|staff| !staff.is_empty())
                .collect();
            if staves.is_empty() {
                continue;
            }
            let index = parts.len() + 1;
            parts.push(build_part(staves, index, &self.defaults, &rehearsal_marks));
        }
        if parts.is_empty() {
            let voice = VoiceState::new(&self.defaults);
            let mut measures = voice.measures;
            measures[0].number = 1;
            parts.push(build_part(
                vec![vec![ReadVoice {
                    measures,
                    name: None,
                    short_name: None,
                    transposition: None,
                    program: None,
                }]],
                1,
                &self.defaults,
                &rehearsal_marks,
            ));
        }
        parts
    }
}

/// One part from its staves' voices.
fn build_part(
    staves: Vec<Vec<ReadVoice>>,
    index: usize,
    defaults: &Defaults,
    rehearsal_marks: &BTreeMap<usize, String>,
) -> Part {
    let all = || staves.iter().flatten();
    let count = all().map(|v| v.measures.len()).max().unwrap_or(0);
    let lead = &staves[0][0];
    let mut measures = Vec::with_capacity(count);
    for i in 0..count {
        let first = lead.measures.get(i);
        let mut attributes = first.map(|m| m.attributes.clone()).unwrap_or_default();
        attributes.clef = None;
        let mut measure = Measure {
            number: first.map_or(i as u32 + 1, |m| m.number),
            attributes,
            voices: Vec::new(),
            barline: first.map(|m| m.barline.clone()).unwrap_or_default(),
            navigation: first.map(|m| m.navigation.clone()).unwrap_or_default(),
            clef_changes: Vec::new(),
            directions: Vec::new(),
            rehearsal_mark: first
                .and_then(|m| m.rehearsal_mark.clone())
                .or_else(|| rehearsal_marks.get(&i).cloned()),
        };
        let mut number = 0u8;
        for (staff, voices) in staves.iter().enumerate() {
            let staff = staff as u8;
            for (position, voice) in voices.iter().enumerate() {
                number = number.saturating_add(1);
                let raw = voice.measures.get(i);
                measure.voices.push(Voice {
                    number,
                    staff,
                    events: raw.map(|m| m.events.clone()).unwrap_or_default(),
                });
                let Some(raw) = raw else { continue };
                measure.directions.extend(
                    raw.directions
                        .iter()
                        .map(|d| Direction { staff, ..d.clone() }),
                );
                if position == 0 {
                    measure.attributes.set_clef(staff, raw.attributes.clef);
                    measure
                        .clef_changes
                        .extend(raw.clef_changes.iter().map(|c| ClefChange { staff, ..*c }));
                }
            }
        }
        measure
            .directions
            .sort_by(|a, b| a.position.total_cmp(&b.position));
        measure
            .clef_changes
            .sort_by(|a, b| a.position.total_cmp(&b.position));
        measures.push(measure);
    }
    infer_ending_extents(&mut measures);
    Part {
        id: format!("P{index}"),
        name: all().find_map(|v| v.name.clone()),
        short_name: all().find_map(|v| v.short_name.clone()),
        measures,
        instrument: Instrument {
            midi_program: lead.program.or(defaults.program),
            transposition: lead
                .transposition
                .or(defaults.transposition)
                .unwrap_or_default(),
        },
        staves: staves.len() as u8,
        tuning: Vec::new(),
        capo: 0,
    }
}

impl VoiceState {
    fn build_note(
        &mut self,
        accidental: Option<Accidental>,
        note: AbcNote,
        octave: i8,
        length_mult: f64,
        tie: Option<AbcTie>,
        unit_length: f64,
    ) -> Note {
        let step = to_step(note);
        // abc_parser's octave is 1 for the uppercase row, 2 for lowercase;
        // scientific pitch notation puts middle C (uppercase, no marks) at 4.
        let scientific_octave = octave + 3;
        let explicit = accidental.map(alter_from_accidental);
        // Only the note right after a tie is tied into.
        if !self.pending_tie {
            self.tied_alters.clear();
        }
        let tied_from = self.tied_alters.remove(&(step, scientific_octave));
        let alter = match (explicit, tied_from) {
            (None, Some(alter)) => alter,
            _ => self.accidentals.read(explicit, step, scientific_octave),
        };
        if tie.is_some() {
            self.tied_alters.insert((step, scientific_octave), alter);
        }
        let duration = quantize(unit_length * length_mult, &mut self.losses);

        let starts_tie = tie.is_some();
        let stops_tie = self.pending_tie;
        let model_tie = match (stops_tie, starts_tie) {
            (true, true) => Tie::StartStop,
            (true, false) => Tie::Stop,
            (false, true) => Tie::Start,
            (false, false) => Tie::None,
        };
        self.pending_tie = starts_tie;

        Note::new(
            Pitch::new(step, alter, scientific_octave),
            duration,
            model_tie,
        )
    }
}

fn rest_duration(
    rest: &AbcRest,
    unit_length: f64,
    measure_quarter_length: f64,
    losses: &mut LossReport,
) -> Duration {
    if matches!(rest, AbcRest::NoteHidden(_) | AbcRest::MeasureHidden(_)) {
        losses.note("invisible rests, made visible");
    }
    match rest {
        AbcRest::Note(len) | AbcRest::NoteHidden(len) => {
            let mult = len.as_ref().map(length_value).unwrap_or(1.0);
            quantize(unit_length * mult, losses)
        }
        // A `Z4`'s further bars are added by the caller.
        AbcRest::Measure(_) | AbcRest::MeasureHidden(_) => quantize(measure_quarter_length, losses),
    }
}

/// The notated duration closest to `quarter_length`, noting when it isn't
/// exact (`C5` at `L:1/8`, a whole-bar rest in 5/4).
fn quantize(quarter_length: f64, losses: &mut LossReport) -> Duration {
    let duration = Duration::from_quarter_length_quantized(quarter_length);
    if (duration.quarter_length() - quarter_length).abs() > 1e-6 {
        losses.note("unusual durations, rounded");
    }
    duration
}

fn scale_event_duration(event: &mut Event, mult: f64) {
    match event {
        Event::Note(n) => n.duration = requantize_scaled(n.duration, mult),
        Event::Rest(r) => r.duration = requantize_scaled(r.duration, mult),
        Event::Chord(notes) => {
            for n in notes.iter_mut() {
                n.duration = requantize_scaled(n.duration, mult);
            }
        }
    }
}

fn requantize_scaled(duration: Duration, mult: f64) -> Duration {
    let tuplet = duration.tuplet;
    let mut scaled = Duration::from_quarter_length_quantized(duration.quarter_length() * mult);
    scaled.tuplet = tuplet;
    scaled
}
