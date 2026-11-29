//! [`Document`] to [`Score`]: lays each staff's timed elements out in
//! measures and voices.

use forte_scores::Document;
use forte_scores::conductor::{Barline as FnfBarline, FlowKind, TextKind};
use forte_scores::note::{
    Articulation as FnfArticulation, Chord as FnfChord, Note as FnfNote, NoteId,
    NoteValue as FnfValue, TupletElement,
};
use forte_scores::staff::{
    ChordRoot as FnfRoot, ClefKind, DynamicMark, Element, Staff as FnfStaff,
};
use scores_core::{
    Articulation, Barline, BarlineType, Beam, ChordKind, ChordRoot, ChordSymbol, Clef, Credits,
    Duration, Dynamic, Event, KeySignature, LossReport, Lyric, Measure, MeasureAttributes, Mode,
    Note, NoteValue, Part, Pitch, Rest, Score, Slur, Step, Syllabic, Tempo, Tie, TimeSignature,
    Tuplet, Voice,
};
use std::collections::HashMap;

/// Times are quarter notes stored as `f32`: anything closer is the same.
const EPSILON: f64 = 1e-3;

/// What [`note_value`] approximates the value `code` as, as a loss name.
fn note_value_loss(code: u8) -> Option<&'static str> {
    match FnfValue::from_code(code) {
        Some(FnfValue::HundredTwentyEighth) => Some("128th notes, read as 64ths"),
        None => Some("unknown note values, read as quarters"),
        Some(_) => None,
    }
}

/// There's no 128th in the model; a missing value reads as a quarter.
fn note_value(code: u8) -> NoteValue {
    match FnfValue::from_code(code) {
        Some(FnfValue::Whole) => NoteValue::Whole,
        Some(FnfValue::Half) => NoteValue::Half,
        Some(FnfValue::Quarter) | None => NoteValue::Quarter,
        Some(FnfValue::Eighth) => NoteValue::Eighth,
        Some(FnfValue::Sixteenth) => NoteValue::Sixteenth,
        Some(FnfValue::ThirtySecond) => NoteValue::ThirtySecond,
        Some(FnfValue::SixtyFourth | FnfValue::HundredTwentyEighth) => NoteValue::SixtyFourth,
    }
}

fn pitch(note: &FnfNote) -> Pitch {
    match note.spelling() {
        Some((step, alter, octave)) => Pitch::new(Step::ALL[step as usize], alter, octave),
        None => Pitch::from_midi_number(note.midi as i32, false),
    }
}

fn clef(kind: ClefKind) -> Option<Clef> {
    match kind {
        ClefKind::Treble => Some(Clef::Treble),
        ClefKind::Bass => Some(Clef::Bass),
        ClefKind::Other(_) => None,
    }
}

fn articulation(kind: FnfArticulation) -> Option<Articulation> {
    match kind {
        FnfArticulation::Staccato => Some(Articulation::Staccato),
        FnfArticulation::Accent => Some(Articulation::Accent),
        FnfArticulation::Other(_) => None,
    }
}

fn dynamic(mark: DynamicMark) -> Option<Dynamic> {
    Some(match mark {
        DynamicMark::Ppp => Dynamic::Ppp,
        DynamicMark::Pp => Dynamic::Pp,
        DynamicMark::P => Dynamic::P,
        DynamicMark::Mp => Dynamic::Mp,
        DynamicMark::Mf => Dynamic::Mf,
        DynamicMark::F => Dynamic::F,
        DynamicMark::Ff => Dynamic::Ff,
        DynamicMark::Fff => Dynamic::Fff,
        DynamicMark::Other(_) => return None,
    })
}

fn chord_root(root: FnfRoot) -> Option<ChordRoot> {
    Some(ChordRoot::new(
        *Step::ALL.get(root.step as usize)?,
        root.alter,
    ))
}

/// One text, its line breaks folded into spaces.
fn one_line(text: &str) -> Option<String> {
    let line = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    (!line.is_empty()).then_some(line)
}

/// A title text's first line, and the lines after it as the subtitle.
fn title_and_subtitle(text: &str) -> (Option<String>, Option<String>) {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let title = lines.next().map(String::from);
    (title, one_line(&lines.collect::<Vec<_>>().join(" ")))
}

/// Who a line of the composer text names.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Role {
    Composer,
    Lyricist,
    /// Music and words alike.
    Both,
    Arranger,
}

/// Labels Forte's templates and users put before a name, lowercase. Ones
/// of several words may be followed by the name directly; one-word ones
/// need a colon or a line of their own (so a name like "Text Meyer" isn't
/// taken for one).
const LABELS: &[(&str, Role)] = &[
    ("musik u. text", Role::Both),
    ("musik und text", Role::Both),
    ("text u. musik", Role::Both),
    ("text und musik", Role::Both),
    ("words and music", Role::Both),
    ("music and lyrics", Role::Both),
    ("music and words", Role::Both),
    ("arranged by", Role::Arranger),
    ("bearbeitung", Role::Arranger),
    ("arrangement", Role::Arranger),
    ("arr.", Role::Arranger),
    ("musik", Role::Composer),
    ("music", Role::Composer),
    ("melodie", Role::Composer),
    ("text", Role::Lyricist),
    ("worte", Role::Lyricist),
    ("words", Role::Lyricist),
    ("lyrics", Role::Lyricist),
];

/// The label `line` starts with, if any, and the rest of it.
fn label(line: &str) -> Option<(Role, &str)> {
    LABELS.iter().find_map(|&(label, role)| {
        let head = line.get(..label.len())?;
        if !head.eq_ignore_ascii_case(label) {
            return None;
        }
        let rest = &line[label.len()..];
        let several_words = label.contains(' ') || label.ends_with('.');
        let trimmed = rest.trim_start();
        let fits = rest.is_empty()
            || trimmed.starts_with(':')
            || (several_words && rest.starts_with(char::is_whitespace));
        fits.then(|| (role, trimmed.trim_start_matches(':').trim()))
    })
}

/// Composer, lyricist and arranger from the composer text, which Forte
/// fills with labelled names ("Musik: A\r\nText: B", "Musik u. Text:\r\n
/// C", "Arranged by D"). A label on a line of its own names the next
/// line; an unlabelled line is the composer's.
fn people(text: &str) -> (Option<String>, Option<String>, Option<String>) {
    let (mut composer, mut lyricist, mut arranger) = (None, None, None);
    let mut pending = None;
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (role, name) = match label(line) {
            Some((role, "")) => {
                pending = Some(role);
                continue;
            }
            Some((role, name)) => (role, name),
            None => (pending.unwrap_or(Role::Composer), line),
        };
        pending = None;
        let set = |field: &mut Option<String>| match field {
            Some(names) => {
                names.push(' ');
                names.push_str(name);
            }
            None => *field = Some(name.to_string()),
        };
        match role {
            Role::Composer => set(&mut composer),
            Role::Lyricist => set(&mut lyricist),
            Role::Both => {
                set(&mut composer);
                set(&mut lyricist);
            }
            Role::Arranger => set(&mut arranger),
        }
    }
    (composer, lyricist, arranger)
}

/// Translates `doc`, noting in `losses` what it holds that the model has
/// no place for (texts, unrecognized marks) or gets only approximately
/// (128th notes).
pub fn convert(doc: &Document, losses: &mut LossReport) -> Score {
    let grid = Grid::new(doc);
    let mut parts = Vec::new();
    for staff in &doc.conductor.staves {
        let lowers = if staff.is_grand_staff() { 2 } else { 1 };
        losses.note_n(
            "other texts",
            staff
                .texts
                .iter()
                .filter(|t| t.kind != TextKind::StaffName && !t.text.trim().is_empty())
                .count(),
        );
        // A grand staff's two staves become one part on two staves.
        let staves = [false, true]
            .into_iter()
            .take(lowers)
            .map(|lower| Part {
                name: staff.name().and_then(one_line).filter(|_| !lower),
                measures: grid.measures(doc, staff, lower, losses),
                ..Part::default()
            })
            .collect();
        let mut part = Part::from_staves(staves);
        part.id = format!("P{}", parts.len() + 1);
        parts.push(part);
    }
    note_conductor_losses(doc, &grid, losses);
    let (title, subtitle) = doc.title().map(title_and_subtitle).unwrap_or_default();
    let (composer, lyricist, arranger) = doc.composer().map(people).unwrap_or_default();
    Score {
        pieces: Vec::new(),
        credits: Credits {
            subtitle,
            lyricist,
            arranger,
            copyright: doc.text(TextKind::Copyright).and_then(one_line),
        },
        title,
        composer,
        parts,
    }
}

/// Notes in `losses` what the conductor (shared by all staves) holds that
/// [`Grid::measures`] doesn't read.
fn note_conductor_losses(doc: &Document, grid: &Grid, losses: &mut LossReport) {
    let conductor = &doc.conductor.staff;
    for text in &conductor.texts {
        if text.text.trim().is_empty() {
            continue;
        }
        match text.kind {
            TextKind::Title | TextKind::Composer | TextKind::StaffName | TextKind::Copyright => {}
            TextKind::Other(_) => losses.note("other texts"),
        }
    }
    for measure in conductor.measures.iter().take(grid.starts.len()) {
        if let Some(FnfBarline::Other(_)) = measure.closing_barline() {
            losses.note("barline styles other than double and final");
        }
    }
    losses.note_n(
        "repeat and jump marks other than repeat signs",
        conductor
            .flow_controls
            .iter()
            .filter(|f| matches!(f.kind, FlowKind::Other(_)))
            .count(),
    );
    // Only a measure's first tempo mark is read.
    let mut marked = vec![false; grid.starts.len()];
    for tempo in conductor
        .tempos
        .iter()
        .filter(|t| !t.fermata && t.bpm > 0.0)
    {
        let time = tempo.time as f64;
        if let Some(i) = (0..grid.starts.len())
            .find(|&i| time >= grid.starts[i] - EPSILON && time < grid.ends[i] - EPSILON)
        {
            if marked[i] {
                losses.note("tempo changes within a measure");
            }
            marked[i] = true;
        }
    }
}

/// A note, rest or chord on one staff, with its tuplet.
struct Timed<'a> {
    time: f64,
    kind: TimedKind<'a>,
    tuplet: Option<Tuplet>,
}

enum TimedKind<'a> {
    Note(&'a FnfNote),
    Chord(&'a FnfChord),
    /// Value code and dots.
    Rest(u8, u8),
}

/// The measures, shared by all staves: where each starts and ends.
struct Grid {
    starts: Vec<f64>,
    ends: Vec<f64>,
}

impl Grid {
    fn new(doc: &Document) -> Self {
        // The first staff's measures; the conductor keeps the same grid. A
        // document without staves has none.
        let starts: Vec<f64> = doc
            .conductor
            .staves
            .first()
            .map(|staff| staff.measures.iter().map(|m| m.start as f64).collect())
            .unwrap_or_default();
        let mut ends: Vec<f64> = starts.iter().skip(1).copied().collect();
        if let Some(&last) = starts.last() {
            let meter = doc
                .conductor
                .staff
                .meters
                .iter()
                .rev()
                .find(|m| m.time as f64 <= last + EPSILON);
            let length = meter.map_or(4.0, |m| m.beats as f64 * 4.0 / m.beat_type as f64);
            ends.push(last + length);
        }
        Self { starts, ends }
    }

    fn index_at(&self, time: f64) -> Option<usize> {
        let i = self.starts.partition_point(|&s| s <= time + EPSILON);
        (i > 0 && time < self.ends[i - 1] - EPSILON).then(|| i - 1)
    }

    fn measures(
        &self,
        doc: &Document,
        staff: &FnfStaff,
        lower: bool,
        losses: &mut LossReport,
    ) -> Vec<Measure> {
        let notation = Notation::new(staff, lower, losses);
        let conductor = &doc.conductor.staff;
        let mut buckets: Vec<Vec<Timed>> = (0..self.starts.len()).map(|_| Vec::new()).collect();
        // Clefs and keys by measure index.
        let mut attributes: Vec<MeasureAttributes> =
            vec![MeasureAttributes::default(); self.starts.len()];
        for (i, measure) in staff.measures.iter().enumerate() {
            for element in &measure.elements {
                match element {
                    Element::Clef(c) if c.lower == lower => {
                        if clef(c.kind).is_none() {
                            losses.note("clefs other than treble and bass");
                        }
                        if let Some(a) = attributes.get_mut(i) {
                            a.clef = clef(c.kind).or(a.clef);
                        }
                    }
                    Element::Key(k) if k.lower == lower => {
                        if let Some(a) = attributes.get_mut(i) {
                            a.key_signature = Some(KeySignature {
                                fifths: k.fifths,
                                mode: Mode::Major,
                            });
                        }
                    }
                    Element::Lyric(_) | Element::Beam(_) => {}
                    _ => {
                        for timed in timed(element, None).into_iter().filter(|t| t.1 == lower) {
                            if let Some(i) = self.index_at(timed.0.time) {
                                buckets[i].push(timed.0);
                            }
                        }
                    }
                }
            }
        }
        let tempos: Vec<(f64, f32)> = conductor
            .tempos
            .iter()
            .filter(|t| !t.fermata && t.bpm > 0.0)
            .map(|t| (t.time as f64, (t.bpm * 10.0).round() / 10.0))
            .collect();
        let fermatas: Vec<f64> = conductor
            .tempos
            .iter()
            .filter(|t| t.fermata_start)
            .map(|t| t.time as f64)
            .collect();
        let mut shown_meter = None;
        let mut out = Vec::with_capacity(self.starts.len());
        for (i, (events, mut attributes)) in buckets.iter_mut().zip(attributes).enumerate() {
            let (start, end) = (self.starts[i], self.ends[i]);
            let in_measure = |t: f64| t >= start - EPSILON && t < end - EPSILON;
            if let Some(m) = conductor
                .meters
                .iter()
                .find(|m| (m.time as f64 - start).abs() < EPSILON)
            {
                let (beats, beat_type) = m.shown.unwrap_or((m.beats, m.beat_type));
                let meter = TimeSignature::new(beats, beat_type);
                if shown_meter != Some(meter) {
                    attributes.time_signature = Some(meter);
                    shown_meter = Some(meter);
                }
            }
            if let Some(&(_, bpm)) = tempos.iter().find(|(t, _)| in_measure(*t)) {
                attributes.tempo = Some(Tempo { bpm });
            }
            events.sort_by(|a, b| a.time.total_cmp(&b.time));
            let mut voices = notation.voices(events, start, end, losses);
            notation.attach_lyrics(&mut voices, start, end, losses);
            for &t in fermatas.iter().filter(|&&t| in_measure(t)) {
                hold(&mut voices, start, t);
            }
            let closing = conductor.measures.get(i).and_then(|m| m.closing_barline());
            let mut barline = Barline {
                kind: match closing {
                    Some(FnfBarline::Double) => BarlineType::LightLight,
                    Some(FnfBarline::Final) => BarlineType::LightHeavy,
                    _ => BarlineType::Regular,
                },
                ..Default::default()
            };
            // Forte's repeat signs can sit inside a measure (completing a
            // pickup); the model only has them at barlines.
            for flow in &conductor.flow_controls {
                let t = flow.time as f64;
                match flow.kind {
                    FlowKind::RepeatStart if in_measure(t) => barline.repeat_start = true,
                    FlowKind::RepeatEnd if t > start + EPSILON && t <= end + EPSILON => {
                        barline.repeat_end = Some(2)
                    }
                    _ => {}
                }
            }
            out.push(Measure {
                directions: Vec::new(),
                rehearsal_mark: None,
                clef_changes: Vec::new(),
                number: i as u32 + 1,
                attributes,
                voices,
                barline,
                navigation: Vec::new(),
            });
        }
        out
    }
}

/// A measure element's notes, rests and chords, each with whether it's on
/// the lower staff.
fn timed(element: &Element, tuplet: Option<Tuplet>) -> Vec<(Timed<'_>, bool)> {
    let one = |time: f32, kind, lower| {
        vec![(
            Timed {
                time: time as f64,
                kind,
                tuplet,
            },
            lower,
        )]
    };
    match element {
        Element::Note(n) => one(n.time, TimedKind::Note(n), n.lower),
        Element::Rest(r) => one(r.time, TimedKind::Rest(r.value, r.dots), r.lower),
        Element::Chord(c) if !c.notes.is_empty() => one(c.time, TimedKind::Chord(c), c.lower),
        Element::Tuplet(t) => {
            let tuplet = (t.actual > 0 && t.normal > 0).then_some(Tuplet {
                actual: t.actual,
                normal: t.normal,
            });
            t.elements
                .iter()
                .flat_map(|e| match e {
                    TupletElement::Note(n) => one(n.time, TimedKind::Note(n), n.lower),
                    TupletElement::Rest(r) => {
                        one(r.time, TimedKind::Rest(r.value, r.dots), r.lower)
                    }
                    TupletElement::Chord(c) if !c.notes.is_empty() => {
                        one(c.time, TimedKind::Chord(c), c.lower)
                    }
                    TupletElement::Chord(_) => Vec::new(),
                })
                .map(|(mut t, lower)| {
                    t.tuplet = tuplet;
                    (t, lower)
                })
                .collect()
        }
        _ => Vec::new(),
    }
}

/// Note attachments, collected per staff before the measures are built.
struct Notation {
    ties: HashMap<NoteId, Tie>,
    slurs: HashMap<NoteId, Slur>,
    /// By event time.
    chord_symbols: Vec<(f64, ChordSymbol)>,
    dynamics: Vec<(f64, Dynamic)>,
    /// By time, in time order.
    lyrics: Vec<(f64, Lyric)>,
    /// Each beamed note's place in its beam (all of a chord's notes alike).
    beams: HashMap<NoteId, Beam>,
}

impl Notation {
    fn new(staff: &FnfStaff, lower: bool, losses: &mut LossReport) -> Self {
        let mut ties = HashMap::new();
        for span in &staff.ties {
            for pair in span.notes.windows(2) {
                let start = ties.entry(pair[0]).or_insert(Tie::None);
                *start = if matches!(*start, Tie::Stop) {
                    Tie::StartStop
                } else {
                    Tie::Start
                };
                let stop = ties.entry(pair[1]).or_insert(Tie::None);
                *stop = if matches!(*stop, Tie::Start) {
                    Tie::StartStop
                } else {
                    Tie::Stop
                };
            }
        }
        let mut slurs = HashMap::new();
        for span in &staff.slurs {
            if let (Some(&first), Some(&last)) = (span.notes.first(), span.notes.last())
                && first != last
            {
                let s = slurs.entry(first).or_insert(Slur::None);
                *s = Slur::from_flags(true, s.stops());
                let s = slurs.entry(last).or_insert(Slur::None);
                *s = Slur::from_flags(s.starts(), true);
            }
        }
        let chord_symbols = staff
            .measures
            .iter()
            .flat_map(|m| &m.elements)
            .filter_map(|e| match e {
                Element::ChordSymbol(c) if c.lower == lower => Some(c),
                _ => None,
            })
            .filter_map(|c| {
                let Some(root) = chord_root(c.root) else {
                    losses.note("unreadable chord symbols");
                    return None;
                };
                let mut symbol = ChordSymbol::new(root, ChordKind::from_suffix(&c.suffix));
                symbol.bass = c.bass.and_then(chord_root);
                Some((c.time as f64, symbol))
            })
            .collect();
        let dynamics = staff
            .dynamics
            .iter()
            .filter(|d| d.lower == lower)
            .filter_map(|d| {
                let Some(mark) = dynamic(d.mark) else {
                    losses.note("unrecognized dynamics");
                    return None;
                };
                Some((d.time as f64, mark))
            })
            .collect();
        Self {
            ties,
            slurs,
            chord_symbols,
            dynamics,
            lyrics: lyrics(staff, lower),
            beams: beams(staff),
        }
    }

    /// Puts each lyric syllable on the note or chord starting at its time
    /// (in the first voice that has one there).
    fn attach_lyrics(&self, voices: &mut [Voice], start: f64, end: f64, losses: &mut LossReport) {
        let in_measure = |time: f64| time >= start - EPSILON && time < end - EPSILON;
        for (time, lyric) in self.lyrics.iter().filter(|(t, _)| in_measure(*t)) {
            let note = voices.iter_mut().find_map(|voice| {
                let mut t = start;
                voice.events.iter_mut().find_map(|event| {
                    let at = (t - time).abs() < EPSILON;
                    t += event.duration().quarter_length();
                    event.notes_mut().first_mut().filter(|_| at)
                })
            });
            match note {
                Some(note) => note.lyrics.push(lyric.clone()),
                None => losses.note("lyrics not under a note"),
            }
        }
    }

    fn note(&self, data: &FnfNote, duration: Duration, losses: &mut LossReport) -> Note {
        let mut note = Note::new(
            pitch(data),
            duration,
            self.ties.get(&data.id).copied().unwrap_or_default(),
        );
        note.slur = self.slurs.get(&data.id).copied().unwrap_or_default();
        note.beam = self.beams.get(&data.id).copied();
        note.articulations = data
            .articulations
            .iter()
            .filter_map(|&k| {
                let articulation = articulation(k);
                if articulation.is_none() {
                    losses.note("articulations other than staccato and accent");
                }
                articulation
            })
            .collect();
        note
    }

    /// Spreads a measure's events (sorted by time) over voices: each goes
    /// to the first voice that has finished by its start, rests filling
    /// any gap before it.
    fn voices(
        &self,
        events: &[Timed],
        start: f64,
        end: f64,
        losses: &mut LossReport,
    ) -> Vec<Voice> {
        // (cursor, events) per voice.
        let mut voices: Vec<(f64, Vec<Event>)> = Vec::new();
        for event in events {
            let (event_out, length) = self.event(event, start, end, losses);
            let free = voices
                .iter()
                .position(|(cursor, _)| *cursor <= event.time + EPSILON);
            // A rest that the voice before it overran (a 128th read as a
            // 64th) is cut short instead of opening another voice.
            if free.is_none()
                && let Event::Rest(_) = event_out
                && let Some((cursor, list)) = voices
                    .iter_mut()
                    .find(|(cursor, _)| *cursor < event.time + length - EPSILON)
            {
                let rest_end = event.time + length;
                list.extend(rests(rest_end - *cursor).into_iter().map(Event::Rest));
                *cursor = cursor.max(rest_end);
                continue;
            }
            let slot = match free {
                Some(i) => i,
                None => {
                    voices.push((start, Vec::new()));
                    voices.len() - 1
                }
            };
            let (cursor, list) = &mut voices[slot];
            list.extend(rests(event.time - *cursor).into_iter().map(Event::Rest));
            list.push(event_out);
            *cursor = event.time + length;
        }
        let mut voices: Vec<Voice> = voices
            .into_iter()
            .enumerate()
            .map(|(i, (_, events))| Voice {
                staff: 0,
                number: i as u8 + 1,
                events,
            })
            .collect();
        if voices.is_empty() {
            voices.push(Voice {
                staff: 0,
                number: 1,
                events: rests(end - start).into_iter().map(Event::Rest).collect(),
            });
        }
        self.attach(&mut voices, start, end);
        voices
    }

    /// Chord symbols go on the event sounding at their time, dynamics on
    /// the first note at or after it.
    fn attach(&self, voices: &mut [Voice], start: f64, end: f64) {
        let Some(first) = voices.first_mut() else {
            return;
        };
        let mut timed = Vec::new();
        let mut t = start;
        for (i, event) in first.events.iter().enumerate() {
            timed.push((t, i));
            t += event.duration().quarter_length();
        }
        let in_measure = |time: f64| time >= start - EPSILON && time < end - EPSILON;
        for (time, symbol) in self.chord_symbols.iter().filter(|(t, _)| in_measure(*t)) {
            if let Some(&(_, i)) = timed.iter().rev().find(|(t, _)| *t <= time + EPSILON) {
                first.events[i].set_chord_symbol(Some(symbol.clone()));
            }
        }
        for (time, dynamic) in self.dynamics.iter().filter(|(t, _)| in_measure(*t)) {
            let target = timed
                .iter()
                .filter(|(t, _)| *t >= time - EPSILON)
                .map(|&(_, i)| i)
                .find(|&i| !matches!(first.events[i], Event::Rest(_)));
            let note = match target.map(|i| &mut first.events[i]) {
                Some(Event::Note(n)) => Some(n),
                Some(Event::Chord(notes)) => notes.first_mut(),
                _ => None,
            };
            if let Some(note) = note {
                note.dynamic = Some(dynamic.clone());
            }
        }
    }

    /// The model event, and its length in quarter notes.
    fn event(&self, event: &Timed, start: f64, end: f64, losses: &mut LossReport) -> (Event, f64) {
        let code = match event.kind {
            TimedKind::Note(n) => n.value,
            TimedKind::Chord(c) => c.value,
            TimedKind::Rest(code, _) => code,
        };
        if let Some(loss) = note_value_loss(code) {
            losses.note(loss);
        }
        let duration = |code: u8, dots: u8| Duration {
            base: note_value(code),
            dots,
            tuplet: event.tuplet,
        };
        let out = match event.kind {
            TimedKind::Note(n) => Event::Note(self.note(n, duration(n.value, n.dots), losses)),
            TimedKind::Chord(c) => {
                // Members' own value codes aren't reliable: the chord's is.
                let d = duration(c.value, c.dots());
                let mut notes: Vec<Note> =
                    c.notes.iter().map(|n| self.note(n, d, losses)).collect();
                let beam = notes.iter().find_map(|n| n.beam);
                for (i, note) in notes.iter_mut().enumerate() {
                    note.beam = beam.filter(|_| i == 0);
                }
                Event::Chord(notes)
            }
            // A whole rest also stands for a full measure in any meter.
            TimedKind::Rest(1, 0)
                if event.tuplet.is_none()
                    && (event.time - start).abs() < EPSILON
                    && ((end - start) - 4.0).abs() > EPSILON =>
            {
                Event::Rest(Rest::new(Duration::from_quarter_length_quantized(
                    end - start,
                )))
            }
            TimedKind::Rest(code, dots) => Event::Rest(Rest::new(duration(code, dots))),
        };
        let length = out.duration().quarter_length();
        // A rest running past the barline is cut back to it.
        if let Event::Rest(_) = out
            && event.time + length > end + EPSILON
            && let Some(rest) = rests(end - event.time).into_iter().next()
        {
            let length = rest.duration.quarter_length();
            return (Event::Rest(rest), length);
        }
        (out, length)
    }
}

/// The staff's lyric syllables on staff `lower`, by time: a trailing
/// hyphen joins a syllable to the next one, a trailing underscore holds it
/// over the following notes.
fn lyrics(staff: &FnfStaff, lower: bool) -> Vec<(f64, Lyric)> {
    let mut syllables: Vec<(f64, &str)> = staff
        .measures
        .iter()
        .flat_map(|m| &m.elements)
        .filter_map(|e| match e {
            Element::Lyric(l) if l.lower == lower && !l.text.trim().is_empty() => {
                Some((l.time as f64, l.text.trim()))
            }
            _ => None,
        })
        .collect();
    syllables.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut previous_continues = false;
    syllables
        .into_iter()
        .map(|(time, text)| {
            let extend = text.ends_with('_');
            let text = text.trim_end_matches('_').trim_end();
            let continues = text.ends_with('-');
            let text = text.trim_end_matches('-').trim_end();
            let mut lyric = Lyric::new(1, text);
            lyric.syllabic = Syllabic::after(previous_continues, continues);
            lyric.extend = extend;
            previous_continues = continues;
            (time, lyric)
        })
        .collect()
}

/// Every beamed note's place in its beam. A beam lists notes; those
/// starting together (a chord's) share a place.
fn beams(staff: &FnfStaff) -> HashMap<NoteId, Beam> {
    let mut times = HashMap::new();
    for element in staff.measures.iter().flat_map(|m| &m.elements) {
        for (timed, _) in timed(element, None) {
            match timed.kind {
                TimedKind::Note(n) => {
                    times.insert(n.id, timed.time);
                }
                TimedKind::Chord(c) => times.extend(c.notes.iter().map(|n| (n.id, timed.time))),
                TimedKind::Rest(..) => {}
            }
        }
    }
    let mut out = HashMap::new();
    for element in staff.measures.iter().flat_map(|m| &m.elements) {
        let Element::Beam(ids) = element else {
            continue;
        };
        let mut starts: Vec<f64> = ids.iter().filter_map(|id| times.get(id).copied()).collect();
        starts.sort_by(f64::total_cmp);
        starts.dedup_by(|a, b| (*a - *b).abs() < EPSILON);
        if starts.len() < 2 {
            continue;
        }
        for id in ids {
            let Some(&time) = times.get(id) else {
                continue;
            };
            let place = starts.iter().position(|&s| (s - time).abs() < EPSILON);
            let beam = match place {
                Some(0) => Beam::Begin,
                Some(i) if i == starts.len() - 1 => Beam::End,
                _ => Beam::Continue,
            };
            out.insert(*id, beam);
        }
    }
    out
}

/// Puts a fermata on every event starting at `time`.
fn hold(voices: &mut [Voice], start: f64, time: f64) {
    for voice in voices {
        let mut t = start;
        for event in &mut voice.events {
            if (t - time).abs() < EPSILON {
                match event {
                    Event::Note(n) => n.fermata = true,
                    Event::Chord(notes) => notes.iter_mut().for_each(|n| n.fermata = true),
                    Event::Rest(r) => r.fermata = true,
                }
            }
            t += event.duration().quarter_length();
        }
    }
}

/// Rests filling `gap` quarter notes, longest first.
fn rests(mut gap: f64) -> Vec<Rest> {
    let mut out = Vec::new();
    while gap > NoteValue::SixtyFourth.quarter_length() - EPSILON {
        let Some(duration) = NoteValue::COMMON
            .iter()
            .flat_map(|&base| [Duration::dotted(base, 1), Duration::new(base)])
            .find(|d| d.quarter_length() <= gap + EPSILON)
        else {
            break;
        };
        gap -= duration.quarter_length();
        out.push(Rest::new(duration));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_gaps_with_rests() {
        let lengths: Vec<f64> = rests(2.5)
            .iter()
            .map(|r| r.duration.quarter_length())
            .collect();
        assert_eq!(lengths, vec![2.0, 0.5]);
        assert_eq!(rests(1.5).len(), 1);
        assert!(rests(0.0).is_empty());
    }

    #[test]
    fn folds_texts_into_one_line() {
        assert_eq!(
            one_line("Musik u. Text:\r\nErhard Dietl").as_deref(),
            Some("Musik u. Text: Erhard Dietl")
        );
        assert_eq!(one_line(" \r\n"), None);
    }
}
