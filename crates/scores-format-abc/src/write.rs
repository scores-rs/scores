//! Builds an [`abc_parser`] parse tree from a [`Score`] and serializes it
//! with the crate's own [`ToABC`] writer, rather than formatting ABC text by
//! hand. The score and each of its [`Score::pieces`] become one tune
//! (`X:1`, `X:2`, ...). Accidentals are written where the key signature and
//! the bar's earlier accidentals don't already give a note's pitch (`=`
//! cancelling either).
//!
//! The header carries the title (`T:`, empty if none), subtitle (a second
//! `T:`), composer (`C:`), lyricist (`C:Words: ...`), arranger
//! (`C:arr. ...`), copyright (`%%abc-copyright`), the first part's meter,
//! tempo (`Q:1/4=...`) and key.
//!
//! Every voice of every part (on every staff) becomes an ABC voice
//! (`V:1`, `V:2`, ... numbered through the tune), unless the score has a
//! single one. A part's first voice's `V:` line has its `name=`/`snm=`,
//! each staff's first voice's its `clef=`, every voice its part's
//! `transpose=` (with a single voice, clef and transposition go on the
//! `K:` line), and a `%%MIDI program` line follows for the part's program.
//! If a part has several voices or staves, a `%%score` line groups them
//! (`(1 2)` on one staff, `{3 4}` a grand staff). The body is written one
//! voice at a time, each on its own line (`[V:1]` and all its measures,
//! followed by its `w:` lyric lines, one per verse), rather than
//! system-by-system - not idiomatic ABC layout, but round-trips correctly
//! through our own reader.
//!
//! Changes of key, meter, tempo and clef are written as inline fields
//! (`[K:D]`, `[M:3/4]`, `[Q:1/4=90]`, `[K:clef=bass]`) where they happen,
//! partway through a measure for a clef change; rehearsal marks as `[P:A]`
//! and text directions as placed annotations (`"^dolce"`, `"_sotto voce"`)
//! before the note they stand at.
//!
//! Before each note/chord/rest come its slur start (`(`, `.(` for a dotted
//! or dashed slur), chord symbol (`"Am7"`) and then its decorations:
//! fermata, articulations, ornaments, technical marks (`u`/`v`, `!open!`,
//! `!plus!`, `!0!`..`!5!`), `!arpeggio!`, lines (`!8va(!`, `!ped!`,
//! `!-(!`, ...), dynamic (`!mf!`) and hairpin (`!<(!`, `!>(!`, and
//! `!<)!`/`!>)!` matching whichever was open). A slur's end (`)`) follows
//! its note. A chord's marks are taken from its first note. Marks ABC has
//! no decoration for (e.g. `Articulation::Doit`, `Ornament::Schleifer`,
//! `Dynamic::Other`) are dropped; `Other` articulations/ornaments are
//! written verbatim as `!name!`. A rest keeps only its fermata and chord
//! symbol. Segno/Coda signs are written at the start of their measure and
//! jumps (`!D.C.!`, `!D.S.alcoda!`, `!fine!`, `!dacoda!`, ...) at its end.
//!
//! Each bar token carries the closing measure's style (`|`, `||`, `|]`,
//! `[|`, `.|`, `[|]`; dashed becomes dotted, heavy/heavy-heavy become `|]`)
//! and `:|`, plus the next measure's `|:` and ending number (`|1`, or
//! `|[1,2` for a list); a repeat/ending at the very first measure gets a
//! leading bar token. ABC has no end-of-ending token, so an ending's extent
//! and closed/open hook aren't written; the reader infers them (see
//! the `read` module). A repeat count above 2 isn't expressible (`:|` means
//! twice). A run of consecutive grace notes becomes one `{...}` group;
//! their own marks aren't written, since ABC's grammar doesn't allow
//! decorating a note inside a grace group.
//!
//! What isn't written, or is written approximately, is noted in the
//! [`LossReport`]: cue notes, tablature, cross-staff notes, noteheads,
//! marks with no decoration, and so on.

use crate::accidentals::AccidentalState;
use abc_parser::datatypes::writer::ToABC;
use abc_parser::datatypes::{
    Accidental as AbcAccidental, Annotation, Comment, Decoration, HeaderLine, InfoField,
    Length as AbcLength, LyricLine, LyricSymbol, MusicLine, MusicSymbol, Note as AbcNote,
    Placement as AbcPlacement, Rest as AbcRest, Slur as AbcSlur, Tie as AbcTie, Tune, TuneBody,
    TuneHeader, TuneLine,
};
use scores_core::{
    Articulation, Barline, BarlineType, ChordSymbol, Clef, ClefChange, Direction, Duration, Ending,
    Event, Feature, KeySignature, LineStyle, LossReport, Lyric, Measure, Mode, Navigation, Note,
    Notehead, Ornament, Part, Placement, Result, Score, SpannerType, Step, TechnicalKind, Tempo,
    Tie, TimeSignature, TimeSymbol, Transposition, Wedge, report_unwritten,
};

/// Unit note length (`L:`) every tune is written with, in quarter notes.
const UNIT_LENGTH: f64 = 0.5;

pub fn write(score: &Score, losses: &mut LossReport) -> Result<Vec<u8>> {
    // Tunes are separated by a blank line; `TuneBook`'s own writer puts
    // only a line break between them.
    let tunes: Vec<String> = std::iter::once(score)
        .chain(&score.pieces)
        .enumerate()
        .map(|(index, piece)| {
            report_unwritten(piece, can_write, losses);
            write_tune(piece, index + 1, losses).to_abc() + "\n"
        })
        .collect();
    Ok(tunes.join("\n").into_bytes())
}

/// The model features ABC takes. Note lengths are multiples of `L:`, so
/// every value fits; ornaments without a decoration (two-note tremolos
/// among them) are reported as they're met.
fn can_write(feature: Feature) -> bool {
    match feature {
        Feature::Clef(clef) => clef != Clef::Tab,
        Feature::SlurStyle | Feature::NoteValue(_) => true,
        Feature::ChurchMode(_) | Feature::GraceSlash => true,
        Feature::TimeSymbol(symbol) => symbol != TimeSymbol::SingleNumber,
        Feature::CompositeMeter { mixed_beat_types } => !mixed_beat_types,
        Feature::Barline(kind) => kind != BarlineType::LightHeavyLight,
        Feature::Cue => false,
        Feature::ClefChange => true,
        Feature::Lyric
        | Feature::Credit(_)
        | Feature::ShortName
        | Feature::Direction
        | Feature::RehearsalMark => true,
        Feature::TremoloPair => true,
        Feature::Tuning | Feature::TabPosition => false,
        Feature::Piece => true,
        Feature::Technical(kind) => matches!(
            kind,
            TechnicalKind::Fingering | TechnicalKind::Bowing | TechnicalKind::OpenOrStopped
        ),
        Feature::Arpeggio => true,
        Feature::Spanner(kind) => kind != SpannerType::Line,
    }
}

/// One ABC voice: a model voice of a part, on one of its staves.
struct Entry<'a> {
    part: &'a Part,
    staff: u8,
    number: u8,
    id: String,
    first_in_part: bool,
    first_on_staff: bool,
}

/// The ABC voices of `score`'s parts, in order.
fn entries<'a>(score: &'a Score, losses: &mut LossReport) -> Vec<Entry<'a>> {
    let mut entries = Vec::new();
    for part in &score.parts {
        let last = part.staff_count() - 1;
        let mut first_in_part = true;
        for staff in 0..=last {
            let mut numbers: Vec<u8> = part
                .measures
                .iter()
                .flat_map(|m| &m.voices)
                .filter(|v| v.staff.min(last) == staff)
                .map(|v| v.number)
                .collect();
            numbers.sort_unstable();
            numbers.dedup();
            if numbers.is_empty() {
                if staff == 0 && last == 0 {
                    numbers.push(1);
                } else {
                    losses.note("staves without a voice");
                }
            }
            for (index, number) in numbers.into_iter().enumerate() {
                entries.push(Entry {
                    part,
                    staff,
                    number,
                    id: (entries.len() + 1).to_string(),
                    first_in_part,
                    first_on_staff: index == 0,
                });
                first_in_part = false;
            }
        }
        let cross = part
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.events)
            .flat_map(Event::notes)
            .filter(|n| n.staff.is_some())
            .count();
        losses.note_n("cross-staff notes", cross);
    }
    entries
}

/// Text for a header field or annotation: one line, no `%` (a comment)
/// or `"`.
fn clean(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\n' | '\r' => ' ',
            '"' => '\'',
            c => c,
        })
        .filter(|&c| c != '%')
        .collect()
}

fn field(name: char, value: impl Into<String>) -> HeaderLine {
    HeaderLine::Field(InfoField(name, value.into()), None)
}

fn directive(text: String) -> HeaderLine {
    HeaderLine::Comment(Comment::StylesheetDirective(text))
}

fn write_tune(score: &Score, index: usize, losses: &mut LossReport) -> Tune {
    for part in &score.parts {
        note_part_losses(part, losses);
    }
    let first_attrs = score
        .parts
        .first()
        .and_then(|p| p.measures.first())
        .map(|m| &m.attributes);
    let time_signature = first_attrs
        .and_then(|a| a.time_signature)
        .unwrap_or_default();
    let key_signature = first_attrs
        .and_then(|a| a.key_signature)
        .unwrap_or_default();
    let tempo = first_attrs.and_then(|a| a.tempo);

    let mut header = vec![
        field('X', index.to_string()),
        field('T', score.title.as_deref().map(clean).unwrap_or_default()),
    ];
    let credits = &score.credits;
    if let Some(subtitle) = &credits.subtitle {
        header.push(field('T', clean(subtitle)));
    }
    if let Some(composer) = &score.composer {
        header.push(field('C', clean(composer)));
    }
    if let Some(lyricist) = &credits.lyricist {
        header.push(field('C', format!("Words: {}", clean(lyricist))));
    }
    if let Some(arranger) = &credits.arranger {
        header.push(field('C', format!("arr. {}", clean(arranger))));
    }
    if let Some(copyright) = &credits.copyright {
        header.push(directive(format!("abc-copyright {}", clean(copyright))));
    }
    header.push(field('M', meter_to_abc(&time_signature)));
    header.push(field('L', "1/8"));
    if let Some(tempo) = tempo {
        header.push(field('Q', tempo_to_abc(tempo)));
    }

    let entries = entries(score, losses);
    let named = score
        .parts
        .iter()
        .any(|p| p.name.is_some() || p.short_name.is_some());
    let with_voices = entries.len() > 1 || named;
    let mut key_field = key_to_abc(&key_signature);
    if with_voices {
        for entry in &entries {
            header.push(field('V', voice_definition(entry)));
            if entry.first_in_part
                && let Some(program) = entry.part.instrument.midi_program
            {
                header.push(directive(format!("MIDI program {program}")));
            }
        }
        if score.parts.len() < entries.len() {
            header.push(directive(format!("score {}", grouping(&entries))));
        }
    } else if let Some(entry) = entries.first() {
        let part = entry.part;
        if let Some(program) = part.instrument.midi_program {
            header.push(directive(format!("MIDI program {program}")));
        }
        if let Some(clef) = declared_clef(part, 0) {
            key_field.push_str(&format!(" clef={clef}"));
        }
        let transposition = part.instrument.transposition;
        if transposition.chromatic != 0 {
            key_field.push_str(&format!(" transpose={}", transposition.chromatic));
        }
    }
    header.push(field('K', key_field));

    let start = Settings {
        key: key_signature,
        meter: time_signature,
        tempo,
    };
    let mut body = Vec::new();
    for entry in &entries {
        write_voice(entry, with_voices, start, &mut body, losses);
    }
    Tune::new(TuneHeader::new(header), Some(TuneBody::new(body)))
}

/// A `V:` line's value: the id, plus its part's names, its staff's clef
/// and its part's transposition where they apply.
fn voice_definition(entry: &Entry) -> String {
    let part = entry.part;
    let mut value = entry.id.clone();
    if entry.first_in_part {
        if let Some(name) = &part.name {
            value.push_str(&format!(" name=\"{}\"", clean(name)));
        }
        if let Some(name) = &part.short_name {
            value.push_str(&format!(" snm=\"{}\"", clean(name)));
        }
    }
    if entry.first_on_staff
        && let Some(clef) = declared_clef(part, entry.staff)
    {
        value.push_str(&format!(" clef={clef}"));
    }
    let transposition = part.instrument.transposition;
    if transposition.chromatic != 0 {
        value.push_str(&format!(" transpose={}", transposition.chromatic));
    }
    value
}

/// The `%%score` grouping of the voices: `(1 2)` for voices sharing a
/// staff, `{...}` around a part's staves.
fn grouping(entries: &[Entry]) -> String {
    let mut groups = Vec::new();
    let mut index = 0;
    while index < entries.len() {
        let part = entries[index].part;
        let mut staves = Vec::new();
        while index < entries.len() && std::ptr::eq(entries[index].part, part) {
            let staff = entries[index].staff;
            let mut ids = Vec::new();
            while index < entries.len()
                && std::ptr::eq(entries[index].part, part)
                && entries[index].staff == staff
            {
                ids.push(entries[index].id.as_str());
                index += 1;
            }
            staves.push(match ids.as_slice() {
                [id] => id.to_string(),
                ids => format!("({})", ids.join(" ")),
            });
        }
        groups.push(match staves.as_slice() {
            [staff] => staff.clone(),
            staves => format!("{{{}}}", staves.join(" ")),
        });
    }
    groups.join(" ")
}

/// The clef `staff` starts with.
fn initial_clef(part: &Part, staff: u8) -> Option<Clef> {
    part.measures.first()?.attributes.clef_of(staff)
}

/// The clef to name on a `K:`/`V:` line: `staff`'s first one, unless it
/// is the treble clef every voice starts with.
fn declared_clef(part: &Part, staff: u8) -> Option<String> {
    initial_clef(part, staff)
        .filter(|&clef| clef != Clef::Treble)
        .and_then(clef_to_abc)
}

/// A clef's ABC name (`treble`, `bass3`, `alto1`, `treble-8`); none for a
/// tab clef.
pub(crate) fn clef_to_abc(clef: Clef) -> Option<String> {
    let base = match clef.base() {
        Clef::Treble => "treble",
        Clef::FrenchViolin => "treble1",
        Clef::Bass => "bass",
        Clef::BaritoneF => "bass3",
        Clef::Alto => "alto",
        Clef::Soprano => "alto1",
        Clef::MezzoSoprano => "alto2",
        Clef::Tenor => "tenor",
        Clef::BaritoneC => "alto5",
        Clef::Percussion => "perc",
        Clef::Blank => "none",
        _ => return None,
    };
    let octave = match clef.octave_change() {
        -2 => "-15",
        -1 => "-8",
        1 => "+8",
        2 => "+15",
        _ => "",
    };
    Some(format!("{base}{octave}"))
}

/// `Q:`'s value: quarter notes per minute.
fn tempo_to_abc(tempo: Tempo) -> String {
    format!("1/4={}", tempo.bpm)
}

/// Notes what a part holds outside its notes that its tune can't carry:
/// a transposition `transpose=` can't spell, and barline/repeat/ending
/// details.
fn note_part_losses(part: &Part, losses: &mut LossReport) {
    let transposition = part.instrument.transposition;
    if !transposition.is_none()
        && Transposition::from_chromatic(transposition.chromatic) != transposition
    {
        losses.note("transposition intervals, approximated");
    }
    for measure in &part.measures {
        let barline = &measure.barline;
        if barline.repeat_end.is_some_and(|times| times > 2) {
            losses.note("repeat counts above two");
        }
        if matches!(
            barline.kind,
            BarlineType::Dashed
                | BarlineType::Heavy
                | BarlineType::HeavyHeavy
                | BarlineType::Tick
                | BarlineType::Short
        ) {
            losses.note("barline styles, approximated");
        }
    }
    losses.note_n(
        "ending brackets, approximated",
        misinferred_endings(&part.measures),
    );
}

/// The key, meter and tempo in effect, as the reader will have them.
#[derive(Clone, Copy)]
struct Settings {
    key: KeySignature,
    meter: TimeSignature,
    tempo: Option<Tempo>,
}

/// Writes one voice's music line and its `w:` lines.
fn write_voice(
    entry: &Entry,
    with_voices: bool,
    start: Settings,
    body: &mut Vec<TuneLine>,
    losses: &mut LossReport,
) {
    let part = entry.part;
    let measures = &part.measures;
    let last_staff = part.staff_count() - 1;
    let mut symbols = Vec::new();
    let mut writer = VoiceWriter {
        accidentals: AccidentalState::new(start.key.fifths),
        ..VoiceWriter::default()
    };
    let mut settings = start;
    let mut clef = initial_clef(part, entry.staff).unwrap_or_default();
    if with_voices {
        symbols.push(MusicSymbol::InlineField(
            InfoField('V', entry.id.clone()),
            true,
        ));
        symbols.push(MusicSymbol::Space(" ".to_string()));
    }
    // A repeat/ending starting at the very first measure needs a leading
    // bar token (`|:`, `|1`) - every later one is written on the bar
    // closing the previous measure.
    if let Some(first) = measures.first()
        && (first.barline.repeat_start || ending_starting_at(measures, 0).is_some())
    {
        let token = if first.barline.repeat_start {
            "|:"
        } else {
            "|"
        };
        push_bar(
            token.to_string(),
            ending_starting_at(measures, 0),
            &mut symbols,
        );
        symbols.push(MusicSymbol::Space(" ".to_string()));
    }
    let inline = |name: char, value: String, symbols: &mut Vec<MusicSymbol>| {
        symbols.push(MusicSymbol::InlineField(InfoField(name, value), true));
        symbols.push(MusicSymbol::Space(" ".to_string()));
    };
    let mut events_of_voice = Vec::new();
    for (index, measure) in measures.iter().enumerate() {
        if index > 0 {
            symbols.push(MusicSymbol::Space(" ".to_string()));
        }
        if entry.first_in_part
            && let Some(mark) = &measure.rehearsal_mark
        {
            inline('P', clean(mark).replace(']', ")"), &mut symbols);
        }
        let attributes = &measure.attributes;
        let mut key_change = Vec::new();
        if let Some(key) = attributes.key_signature
            && key != settings.key
        {
            key_change.push(key_to_abc(&key));
            settings.key = key;
            writer.accidentals.set_key(key.fifths);
        }
        if entry.first_on_staff
            && index > 0
            && let Some(new) = attributes.clef_of(entry.staff)
            && new != clef
        {
            clef = new;
            if let Some(name) = clef_to_abc(new) {
                key_change.push(format!("clef={name}"));
            }
        }
        if !key_change.is_empty() {
            inline('K', key_change.join(" "), &mut symbols);
        }
        if let Some(meter) = attributes.time_signature
            && meter != settings.meter
        {
            inline('M', meter_to_abc(&meter), &mut symbols);
            settings.meter = meter;
        }
        if let Some(tempo) = attributes.tempo
            && Some(tempo) != settings.tempo
        {
            if entry.first_in_part {
                inline('Q', tempo_to_abc(tempo), &mut symbols);
            }
            settings.tempo = Some(tempo);
        }
        let (opening, closing) = navigation_decorations(&measure.navigation);
        if entry.first_in_part {
            symbols.extend(opening.into_iter().map(MusicSymbol::Decoration));
        }
        let on_staff = |staff: u8| entry.first_on_staff && staff.min(last_staff) == entry.staff;
        let marks = Marks {
            directions: measure
                .directions
                .iter()
                .filter(|d| on_staff(d.staff))
                .collect(),
            clef_changes: measure
                .clef_changes
                .iter()
                .filter(|c| on_staff(c.staff))
                .collect(),
        };
        let events = measure
            .voices
            .iter()
            .find(|v| v.number == entry.number && v.staff.min(last_staff) == entry.staff)
            .map(|v| v.events.as_slice())
            .unwrap_or_default();
        writer.write_events(events, &marks, &mut symbols);
        if let Some(change) = marks.clef_changes.last() {
            clef = change.clef;
        }
        events_of_voice.push(events);
        if entry.first_in_part {
            symbols.extend(closing.into_iter().map(MusicSymbol::Decoration));
        }
        writer.accidentals.new_bar();
        let next = measures.get(index + 1);
        let token = barline_token(&measure.barline, next.map(|m| &m.barline), next.is_none());
        push_bar(token, ending_starting_at(measures, index + 1), &mut symbols);
    }
    losses.merge(&writer.losses);
    body.push(TuneLine::Music(MusicLine::new(symbols)));
    body.extend(lyric_lines(&events_of_voice, losses));
}

/// The text directions and clef changes to write in a voice's measure.
struct Marks<'a> {
    directions: Vec<&'a Direction>,
    clef_changes: Vec<&'a ClefChange>,
}

/// The `w:` lines for a voice's measures, one per verse: a syllable, `*`
/// or (after a syllable held over further notes) `_` for every note and
/// chord, a `|` after every measure.
fn lyric_lines(measures: &[&[Event]], losses: &mut LossReport) -> Vec<TuneLine> {
    let notes = || {
        measures.iter().flat_map(|events| {
            events
                .iter()
                .filter(|e| !e.is_grace())
                .filter_map(|e| e.notes().first())
        })
    };
    let grace_lyrics = measures
        .iter()
        .flat_map(|events| events.iter())
        .filter(|e| e.is_grace())
        .flat_map(|e| e.notes())
        .map(|n| n.lyrics.len())
        .sum();
    losses.note_n("lyrics on grace notes", grace_lyrics);
    let verses = notes()
        .flat_map(|n| n.lyrics.iter().map(|l| l.verse))
        .max()
        .unwrap_or(0);
    let mut lines = Vec::new();
    for verse in 1..=verses {
        let mut text = String::new();
        let mut held = false;
        let mut held_written = true;
        for events in measures {
            for event in events.iter().filter(|e| !e.is_grace()) {
                let Some(note) = event.notes().first() else {
                    continue;
                };
                match note.lyrics.iter().find(|l| l.verse == verse) {
                    Some(lyric) => {
                        if !held_written {
                            losses.note("lyric extenders");
                        }
                        text.push_str(&syllable(lyric));
                        text.push(if lyric.syllabic.continues() { '-' } else { ' ' });
                        held = lyric.extend;
                        held_written = !held;
                    }
                    None if held => {
                        text.push_str("_ ");
                        held_written = true;
                    }
                    None => text.push_str("* "),
                }
            }
            text.push_str("| ");
        }
        if !held_written {
            losses.note("lyric extenders");
        }
        // The syllables are already in ABC form; the writer copies them.
        lines.push(TuneLine::Lyric(LyricLine::new(vec![
            LyricSymbol::Syllable(text.trim_end().to_string()),
        ])));
    }
    lines
}

/// A syllable as written in a `w:` line: spaces as `~`, hyphens as `\-`,
/// a label before it joined with `~`.
fn syllable(lyric: &Lyric) -> String {
    let escape = |text: &str| -> String {
        let mut out = String::new();
        for c in text.chars() {
            match c {
                ' ' => out.push('~'),
                '-' => out.push_str("\\-"),
                '_' | '*' | '|' | '\\' | '%' | '\n' | '\r' | '~' => {}
                c => out.push(c),
            }
        }
        out
    };
    let mut text = String::new();
    if let Some(label) = &lyric.label {
        text.push_str(&escape(label));
        text.push('~');
    }
    text.push_str(&escape(&lyric.text));
    if text.is_empty() {
        text.push('*');
    }
    text
}

/// Per-voice state carried across measures while writing.
#[derive(Default)]
struct VoiceWriter {
    /// The hairpin currently open, so its [`Wedge::Stop`] can be written
    /// with the matching `!<)!`/`!>)!`.
    open_wedge: Option<Wedge>,
    /// The key and the bar's accidentals so far, so only the accidentals
    /// they don't imply are written.
    accidentals: AccidentalState,
    losses: LossReport,
}

impl VoiceWriter {
    /// Writes a measure's events, with the directions and clef changes
    /// due before each (the rest after the last).
    fn write_events(&mut self, events: &[Event], marks: &Marks, symbols: &mut Vec<MusicSymbol>) {
        let mut directions = marks.directions.iter().peekable();
        let mut clef_changes = marks.clef_changes.iter().peekable();
        let mut offset = 0.0;
        let mut due = |offset: f64, symbols: &mut Vec<MusicSymbol>| {
            while let Some(change) = clef_changes.next_if(|c| c.position <= offset + 1e-9) {
                if let Some(name) = clef_to_abc(change.clef) {
                    symbols.push(MusicSymbol::InlineField(
                        InfoField('K', format!("clef={name}")),
                        true,
                    ));
                }
            }
            while let Some(direction) = directions.next_if(|d| d.position <= offset + 1e-9) {
                let placement = match direction.placement {
                    Placement::Above => AbcPlacement::Above,
                    Placement::Below => AbcPlacement::Below,
                };
                symbols.push(MusicSymbol::Annotation(Annotation::new(
                    Some(placement),
                    clean(&direction.text),
                )));
            }
        };
        let mut i = 0;
        while i < events.len() {
            if i > 0 {
                symbols.push(MusicSymbol::Space(" ".to_string()));
            }
            due(offset, symbols);
            if is_grace_note(&events[i]) {
                let run_len = events[i..].iter().take_while(|e| is_grace_note(e)).count();
                let symbol = self.grace_notes_symbol(&events[i..i + run_len]);
                symbols.push(symbol);
                i += run_len;
                continue;
            }
            match events[i].duration().tuplet {
                Some(tuplet) => {
                    let run_len = events[i..]
                        .iter()
                        .take_while(|e| e.duration().tuplet == Some(tuplet))
                        .count();
                    symbols.push(MusicSymbol::Tuplet {
                        p: tuplet.actual as u32,
                        q: Some(tuplet.normal as u32),
                        r: Some(run_len as u32),
                    });
                    for (k, event) in events[i..i + run_len].iter().enumerate() {
                        if k > 0 {
                            due(offset, symbols);
                        }
                        self.push_event_symbols(event, symbols);
                        if !event.is_grace() {
                            offset += event.duration().quarter_length();
                        }
                    }
                    i += run_len;
                }
                None => {
                    self.push_event_symbols(&events[i], symbols);
                    offset += events[i].duration().quarter_length();
                    i += 1;
                }
            }
        }
        due(f64::INFINITY, symbols);
    }

    fn push_event_symbols(&mut self, event: &Event, symbols: &mut Vec<MusicSymbol>) {
        if let Event::Chord(notes) = event {
            if notes.iter().any(|n| n.grace) {
                self.losses
                    .note("grace-note chords, written as normal chords");
            }
            if let Some((first, rest)) = notes.split_first() {
                let lost = rest.iter().filter(|n| has_own_marks(n, first)).count();
                self.losses
                    .note_n("marks on chord notes other than the first", lost);
            }
        }
        match event {
            Event::Note(note) => {
                self.push_markers(note, symbols);
                let symbol = self.note_to_symbol(note);
                symbols.push(symbol);
                push_slur_end(note, symbols);
            }
            Event::Rest(rest) => {
                push_chord_symbol(rest.chord_symbol.as_ref(), symbols);
                let unresolved = |name: &str| Decoration::Unresolved(name.to_string());
                if rest.fermata {
                    symbols.push(MusicSymbol::Decoration(Decoration::Fermata));
                }
                if let Some(dynamic) = &rest.dynamic {
                    match crate::dynamic_name(dynamic) {
                        Some(name) => {
                            symbols.push(MusicSymbol::Decoration(unresolved(name)));
                        }
                        None => self.losses.note("dynamics without an ABC decoration"),
                    }
                }
                if let Some(wedge) = rest.wedge {
                    let name = match wedge {
                        Wedge::CrescendoStart => "<(",
                        Wedge::DiminuendoStart => ">(",
                        Wedge::Stop if self.open_wedge == Some(Wedge::DiminuendoStart) => ">)",
                        Wedge::Stop => "<)",
                    };
                    self.open_wedge = (wedge != Wedge::Stop).then_some(wedge);
                    symbols.push(MusicSymbol::Decoration(unresolved(name)));
                }
                let length = length_for(&rest.duration);
                symbols.push(MusicSymbol::Rest(AbcRest::Note(length)));
            }
            Event::Chord(notes) => {
                if let Some(first) = notes.first() {
                    self.push_markers(first, symbols);
                }
                let inner = notes.iter().map(|n| self.note_to_symbol(n)).collect();
                symbols.push(MusicSymbol::Chord {
                    notes: inner,
                    length: None,
                    tie: None,
                });
                if let Some(first) = notes.first() {
                    push_slur_end(first, symbols);
                }
            }
        }
    }

    fn note_to_symbol(&mut self, note: &Note) -> MusicSymbol {
        if note.notehead != Notehead::Normal {
            self.losses.note("noteheads");
        }
        let crate_octave = note.pitch.octave - 3;
        let abc_note = to_abc_note(note.pitch.step);
        let accidental = self
            .accidentals
            .write(note.pitch)
            .map(accidental_from_alter);
        let length = length_for(&note.duration);
        let tie = matches!(note.tie, Tie::Start | Tie::StartStop).then_some(AbcTie::Solid);
        MusicSymbol::new_note(accidental, abc_note, crate_octave, length, tie)
    }

    /// Groups a run of consecutive grace notes into one `{...}`, marked
    /// `{/...}` (acciaccaturas) if its first note has a slash: ABC marks
    /// the group, not each note.
    fn grace_notes_symbol(&mut self, events: &[Event]) -> MusicSymbol {
        let notes = events
            .iter()
            .filter_map(|e| match e {
                Event::Note(n) => {
                    if has_marks(n) {
                        self.losses.note("marks on grace notes");
                    }
                    if n.slur != scores_core::Slur::None {
                        self.losses.note("slurs on grace notes");
                    }
                    Some(self.note_to_symbol(n))
                }
                _ => None,
            })
            .collect();
        let slashed = |e: &Event| matches!(e, Event::Note(n) if n.grace_slash);
        let first = events.first().is_some_and(slashed);
        if events.iter().any(|e| slashed(e) != first) {
            self.losses.note("grace-note slashes on part of a group");
        }
        MusicSymbol::GraceNotes {
            acciaccatura: first.then_some(()),
            notes,
        }
    }

    /// Writes a note's slur start, chord symbol then its decorations - the
    /// order ABC 2.1 prescribes before a note (after any grace notes).
    fn push_markers(&mut self, note: &Note, symbols: &mut Vec<MusicSymbol>) {
        if note.slur.starts() {
            symbols.push(MusicSymbol::Slur(match note.slur_style {
                LineStyle::Solid => AbcSlur::Begin,
                LineStyle::Dotted => AbcSlur::BeginDotted,
                LineStyle::Dashed => {
                    self.losses.note("dashed slurs, written dotted");
                    AbcSlur::BeginDotted
                }
            }));
        }
        push_chord_symbol(note.chord_symbol.as_ref(), symbols);
        let mut decorate = |decoration| symbols.push(MusicSymbol::Decoration(decoration));
        let unresolved = |name: &str| Decoration::Unresolved(name.to_string());
        if note.fermata {
            decorate(Decoration::Fermata);
        }
        for articulation in &note.articulations {
            match decoration_from_articulation(articulation) {
                Some(decoration) => decorate(decoration),
                None => self.losses.note("articulations without an ABC decoration"),
            }
        }
        for ornament in &note.ornaments {
            if !decoration_from_ornament(ornament, &mut decorate) {
                self.losses.note("ornaments without an ABC decoration");
            }
        }
        for technical in &note.technical {
            use scores_core::Technical as T;
            match technical {
                T::UpBow => decorate(Decoration::UpBow),
                T::DownBow => decorate(Decoration::DownBow),
                T::OpenString => decorate(unresolved("open")),
                T::Stopped => decorate(unresolved("plus")),
                T::Fingering(finger) => decorate(unresolved(&finger.to_string())),
                // Reported by the feature scan.
                T::Harmonic | T::StringNumber(_) | T::Other(_) => {}
            }
        }
        if let Some(arpeggio) = note.arpeggio {
            if arpeggio != scores_core::Arpeggio::Plain {
                self.losses.note("arpeggio directions");
            }
            decorate(unresolved("arpeggio"));
        }
        for spanner in &note.spanners {
            if let Some(name) = crate::spanner_name(spanner) {
                decorate(unresolved(name));
            }
        }
        if let Some(dynamic) = &note.dynamic {
            match crate::dynamic_name(dynamic) {
                Some(name) => decorate(unresolved(name)),
                None => self.losses.note("dynamics without an ABC decoration"),
            }
        }
        if let Some(wedge) = note.wedge {
            let name = match wedge {
                Wedge::CrescendoStart => "<(",
                Wedge::DiminuendoStart => ">(",
                Wedge::Stop if self.open_wedge == Some(Wedge::DiminuendoStart) => ">)",
                Wedge::Stop => "<)",
            };
            self.open_wedge = (wedge != Wedge::Stop).then_some(wedge);
            decorate(unresolved(name));
        }
    }
}

/// A slur's end after its note.
fn push_slur_end(note: &Note, symbols: &mut Vec<MusicSymbol>) {
    if note.slur.stops() {
        symbols.push(MusicSymbol::Slur(AbcSlur::End));
    }
}

/// How many endings the reader would infer a different extent or hook for
/// than `measures` give them, since ABC only marks where one starts.
fn misinferred_endings(measures: &[Measure]) -> usize {
    if measures.iter().all(|m| m.barline.ending.is_none()) {
        return 0;
    }
    // The measures as they read back: barline styles as written, endings
    // with nothing but their start.
    let mut reread = measures.to_vec();
    let last = reread.len() - 1;
    for (index, measure) in reread.iter_mut().enumerate() {
        let barline = &mut measure.barline;
        barline.kind = match barline.kind {
            BarlineType::Regular if index == last => BarlineType::LightHeavy,
            BarlineType::Dashed => BarlineType::Dotted,
            BarlineType::Heavy | BarlineType::HeavyHeavy => BarlineType::LightHeavy,
            BarlineType::Tick | BarlineType::Short => BarlineType::Regular,
            kind => kind,
        };
        if let Some(ending) = &mut barline.ending {
            ending.measures = 1;
            ending.closed = false;
        }
    }
    crate::read::infer_ending_extents(&mut reread);
    let extent = |ending: &Ending| (ending.measures, ending.closed);
    measures
        .iter()
        .zip(&reread)
        .filter(
            |(original, reread)| match (&original.barline.ending, &reread.barline.ending) {
                (Some(a), Some(b)) => extent(a) != extent(b),
                _ => false,
            },
        )
        .count()
}

/// `M:`'s value: `C`/`C|` for the symbols, `3+2/8` for a composite meter
/// with one beat type (one with several is written as its total).
fn meter_to_abc(time: &TimeSignature) -> String {
    match time.symbol {
        TimeSymbol::Common if time.beats == 4 && time.beat_type == 4 => return "C".into(),
        TimeSymbol::Cut if time.beats == 2 && time.beat_type == 2 => return "C|".into(),
        _ => {}
    }
    if let Some(composite) = time.composite.filter(|c| c.shares_beat_type()) {
        let groups: Vec<String> = composite.groups().iter().map(|g| g.0.to_string()).collect();
        return format!("{}/{}", groups.join("+"), composite.groups()[0].1);
    }
    format!("{}/{}", time.beats, time.beat_type)
}

fn key_to_abc(key: &KeySignature) -> String {
    let suffix = match key.mode {
        Mode::Major => return crate::fifths_to_tonic(key.fifths).to_string(),
        Mode::Minor => return format!("{}m", crate::fifths_to_tonic_minor(key.fifths)),
        Mode::Ionian => "ion",
        Mode::Dorian => "dor",
        Mode::Phrygian => "phr",
        Mode::Lydian => "lyd",
        Mode::Mixolydian => "mix",
        Mode::Aeolian => "aeo",
        Mode::Locrian => "loc",
    };
    let (step, alter) = key.tonic();
    let accidental = if alter < 0 { "b" } else { "#" };
    format!(
        "{step:?}{}{suffix}",
        accidental.repeat(alter.unsigned_abs() as usize)
    )
}

/// The ending numbers to write in front of `measures[index]`, if an ending
/// bracket starts there. ABC has no end-of-ending token, so the bracket's
/// extent and closedness aren't written (the reader infers them).
fn ending_starting_at(measures: &[Measure], index: usize) -> Option<&[u8]> {
    let ending = measures.get(index)?.barline.ending.as_ref()?;
    (!ending.numbers.is_empty()).then_some(ending.numbers.as_slice())
}

/// `abc_parser`'s bar token only takes a single ending number/range after
/// it (`|1`, `|1-3`), so a list is written as a separate `[1,2` ending.
fn push_bar(token: String, ending: Option<&[u8]>, symbols: &mut Vec<MusicSymbol>) {
    match ending {
        Some([number]) => symbols.push(MusicSymbol::Bar(token, Some(number.to_string()))),
        Some(numbers) => {
            symbols.push(MusicSymbol::Bar(token, None));
            let list = numbers.iter().map(u8::to_string).collect::<Vec<_>>();
            symbols.push(MusicSymbol::Ending(list.join(",")));
        }
        None => symbols.push(MusicSymbol::Bar(token, None)),
    }
}

/// A measure's navigation marks as decorations: Segno/Coda signs are
/// written at the start of the measure (the first list), jump instructions
/// (D.C., Fine, ...) at its end, just before the closing bar (the second).
fn navigation_decorations(navigation: &[Navigation]) -> (Vec<Decoration>, Vec<Decoration>) {
    let unresolved = |name: &str| Decoration::Unresolved(name.to_string());
    let mut opening = Vec::new();
    let mut closing = Vec::new();
    for mark in navigation {
        match mark {
            Navigation::Segno => opening.push(Decoration::Segno),
            Navigation::Coda => opening.push(Decoration::Coda),
            Navigation::DaCapo => closing.push(unresolved("D.C.")),
            Navigation::DaCapoAlFine => closing.push(unresolved("D.C.alfine")),
            Navigation::DaCapoAlCoda => closing.push(unresolved("D.C.alcoda")),
            Navigation::DalSegno => closing.push(unresolved("D.S.")),
            Navigation::DalSegnoAlFine => closing.push(unresolved("D.S.alfine")),
            Navigation::DalSegnoAlCoda => closing.push(unresolved("D.S.alcoda")),
            Navigation::Fine => closing.push(unresolved("fine")),
            Navigation::ToCoda => closing.push(unresolved("dacoda")),
        }
    }
    (opening, closing)
}

/// The bar token closing a measure: its own style and repeat-end mark
/// (`:|`, a prefix) plus the next measure's repeat-start mark (`|:`, a
/// suffix); both may combine (`:|:`). The very last measure of a tune
/// closes with a final bar unless it asks for a specific other style.
/// Styles ABC can't draw fall back to the closest one it can.
fn barline_token(barline: &Barline, next: Option<&Barline>, is_last: bool) -> String {
    let kind = if is_last && barline.kind == BarlineType::Regular {
        BarlineType::LightHeavy
    } else {
        barline.kind
    };
    let (dotted, core) = match kind {
        BarlineType::Regular | BarlineType::Tick | BarlineType::Short => (false, "|"),
        BarlineType::Dotted | BarlineType::Dashed => (true, "|"),
        // ABC has no thin-thick-thin barline: the double is closest.
        BarlineType::LightLight | BarlineType::LightHeavyLight => (false, "||"),
        BarlineType::LightHeavy | BarlineType::Heavy | BarlineType::HeavyHeavy => (false, "|]"),
        BarlineType::HeavyLight => (false, "[|"),
        BarlineType::NoBarline => (false, "[|]"),
    };
    let mut token = String::new();
    if dotted {
        token.push('.');
    }
    if barline.repeat_end.is_some() {
        token.push(':');
    }
    token.push_str(core);
    if next.is_some_and(|b| b.repeat_start) {
        token.push(':');
    }
    token
}

/// An ABC chord symbol is a quoted annotation with no placement prefix.
fn push_chord_symbol(chord_symbol: Option<&ChordSymbol>, symbols: &mut Vec<MusicSymbol>) {
    if let Some(chord_symbol) = chord_symbol {
        symbols.push(MusicSymbol::Annotation(Annotation::new(
            None,
            chord_symbol.to_string(),
        )));
    }
}

/// Whether a note carries any mark a decoration or annotation would write.
fn has_marks(note: &Note) -> bool {
    note.fermata
        || !note.articulations.is_empty()
        || !note.ornaments.is_empty()
        || note.dynamic.is_some()
        || note.wedge.is_some()
        || note.chord_symbol.is_some()
        || !note.technical.is_empty()
        || note.arpeggio.is_some()
        || !note.spanners.is_empty()
}

/// Whether a chord note has marks of its own beyond its chord's first
/// note's, which are the only ones written for the chord.
fn has_own_marks(note: &Note, first: &Note) -> bool {
    note.articulations != first.articulations
        || note.ornaments != first.ornaments
        || note.fermata != first.fermata
        || (note.dynamic.is_some() && note.dynamic != first.dynamic)
        || (note.wedge.is_some() && note.wedge != first.wedge)
        || (note.chord_symbol.is_some() && note.chord_symbol != first.chord_symbol)
        || (!note.technical.is_empty() && note.technical != first.technical)
}

fn is_grace_note(event: &Event) -> bool {
    matches!(event, Event::Note(n) if n.grace)
}

/// A free-text `Other` mark is written as `!name!` unless that would break
/// the decoration syntax.
fn is_writable_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['!', '\n'])
}

fn decoration_from_articulation(articulation: &Articulation) -> Option<Decoration> {
    let unresolved = |name: &str| Some(Decoration::Unresolved(name.to_string()));
    match articulation {
        Articulation::Staccato => Some(Decoration::Staccato),
        Articulation::Accent => Some(Decoration::Accent),
        Articulation::StrongAccent => unresolved("marcato"),
        Articulation::Tenuto => unresolved("tenuto"),
        Articulation::Staccatissimo => unresolved("wedge"),
        Articulation::BreathMark => unresolved("breath"),
        Articulation::Scoop => unresolved("slide"),
        Articulation::Other(s) if s == "up-bow" => Some(Decoration::UpBow),
        Articulation::Other(s) if s == "down-bow" => Some(Decoration::DownBow),
        Articulation::Other(s) if is_writable_name(s) => unresolved(s),
        _ => None,
    }
}

/// Emits the decoration(s) for an ornament; a wavy line is written as a
/// `!trill(!`...`!trill)!` pair spanning just this note. `false` if it has
/// none.
fn decoration_from_ornament(ornament: &Ornament, decorate: &mut impl FnMut(Decoration)) -> bool {
    let unresolved = |name: &str| Decoration::Unresolved(name.to_string());
    match ornament {
        Ornament::TrillMark => decorate(Decoration::Trill),
        Ornament::Mordent => decorate(Decoration::LowerMordent),
        Ornament::InvertedMordent => decorate(Decoration::UpperMordent),
        Ornament::Turn => decorate(unresolved("turn")),
        Ornament::InvertedTurn => decorate(unresolved("invertedturn")),
        Ornament::WavyLine => {
            decorate(unresolved("trill("));
            decorate(unresolved("trill)"));
        }
        Ornament::Tremolo(marks @ 1..=4) => decorate(unresolved(&"/".repeat(*marks as usize))),
        Ornament::Other(s) if s == "roll" => decorate(Decoration::Roll),
        Ornament::Other(s) if is_writable_name(s) => decorate(unresolved(s)),
        _ => return false,
    }
    true
}

/// The note/rest's own written length (base value + dots, ignoring any
/// tuplet ratio - that is instead conveyed by a preceding `MusicSymbol::Tuplet`
/// marker), as an ABC length multiplier relative to [`UNIT_LENGTH`].
fn length_for(duration: &Duration) -> Option<AbcLength> {
    let mut written = duration.base.quarter_length();
    let mut addend = written;
    for _ in 0..duration.dots {
        addend /= 2.0;
        written += addend;
    }
    let multiplier = (written / UNIT_LENGTH) as f32;
    if (multiplier - 1.0).abs() < f32::EPSILON {
        None
    } else {
        Some(AbcLength::new(multiplier))
    }
}

fn to_abc_note(step: Step) -> AbcNote {
    match step {
        Step::A => AbcNote::A,
        Step::B => AbcNote::B,
        Step::C => AbcNote::C,
        Step::D => AbcNote::D,
        Step::E => AbcNote::E,
        Step::F => AbcNote::F,
        Step::G => AbcNote::G,
    }
}

fn accidental_from_alter(alter: i8) -> AbcAccidental {
    match alter {
        2.. => AbcAccidental::DoubleSharp,
        1 => AbcAccidental::Sharp,
        0 => AbcAccidental::Natural,
        -1 => AbcAccidental::Flat,
        ..=-2 => AbcAccidental::DoubleFlat,
    }
}
