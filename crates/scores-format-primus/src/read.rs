use std::collections::HashMap;

use primus_scores::measures::{
    Barline as PriBarline, TimeSignature as PriTimeSignature, TimeStyle,
};
use primus_scores::span::{LineShape, SlurLine};
use primus_scores::{
    DecodedNote, HairpinDirection, LyricConnector, NoteHead, PriDocument, PriFile, SpanEntry,
    Transposition as PriTransposition, VoiceStems, notes::BeamMark,
};
use scores_core::{
    Arpeggio, Barline, Beam, ChordSymbol, ClefChange, CompositeMeter, Credits, Direction, Duration,
    Ending, Event, Instrument, KeySignature, LineStyle, LossReport, Lyric, Measure,
    MeasureAttributes, Mode, Navigation, Note, Ornament, Part, Placement, Rest, Result, Score,
    ScoresError, Slur, Spanner, SpannerKind, Stem, Syllabic, TabPosition, Tempo, Tie,
    TimeSignature, TimeSymbol, Transposition, Voice, Wedge,
};

use crate::convert::{
    TICKS_PER_QUARTER, barline_kind_from_primus, clef_from_primus, clef_loss, duration_from_ticks,
    duration_loss, ending_numbers, marks_from_symbols, navigation_from_text,
    notehead_from_primus, pitch_from_staff_step, rest_durations_filling, symbol_loss,
};

/// Reads a `.pri` file, noting in `losses` what it holds that the model
/// has no place for or gets only approximately: further pieces, lyrics on
/// rests, symbols and lines without a model counterpart, and approximated
/// clefs and durations. Layout (positions, stems, beams, systems) isn't
/// noted.
pub fn read(data: &[u8], losses: &mut LossReport) -> Result<Score> {
    let file = PriFile::from_bytes(data)
        .map_err(|e| ScoresError::Parse(format!("not a .pri file: {e}")))?;
    let doc = &file.document;
    let voices = piece_voices(doc);
    let mut score = read_piece(
        doc,
        0,
        voices.first().map_or(&[][..], Vec::as_slice),
        losses,
    )?;
    for piece in 1..doc.piece_count() {
        let voices = voices.get(piece).map_or(&[][..], Vec::as_slice);
        match read_piece(doc, piece, voices, losses) {
            Ok(read) => score.pieces.push(read),
            Err(_) => losses.note("unreadable further pieces"),
        }
    }
    Ok(score)
}

/// Each piece's voices: a later piece's voices start over at staff 0.
fn piece_voices(doc: &PriDocument) -> Vec<Vec<usize>> {
    let mut pieces: Vec<Vec<usize>> = vec![Vec::new()];
    let mut last_staff = 0;
    for v in 0..doc.voice_count() {
        let Some(staff) = doc.voice_instrument(v) else {
            continue;
        };
        if staff < last_staff {
            pieces.push(Vec::new());
        }
        last_staff = staff;
        pieces.last_mut().expect("never empty").push(v);
    }
    pieces
}

/// Piece `piece` of the document, from its `voices`.
fn read_piece(
    doc: &PriDocument,
    piece: usize,
    voices: &[usize],
    losses: &mut LossReport,
) -> Result<Score> {
    let table = PieceTable::read(doc, piece);
    let (measure_count, measure_ticks, header) = if piece == 0 {
        let count = doc
            .measure_count()
            .ok_or_else(|| ScoresError::Parse("no readable measure table".into()))?;
        let header = doc.header_texts().unwrap_or_default();
        (count, doc.measure_ticks().unwrap_or_default(), header)
    } else {
        let count = table.ticks.len();
        if count == 0 {
            return Err(ScoresError::Parse("no readable measure table".into()));
        }
        let header = doc.piece_header_texts(piece).unwrap_or_default();
        let ticks = voices
            .iter()
            .find_map(|&v| doc.voice_measure_ticks(v))
            .filter(|t| t.len() == count)
            .map(|mut ticks| {
                for (t, n) in ticks.iter_mut().zip(&table.ticks) {
                    if *t == 0 {
                        *t = *n;
                    }
                }
                ticks
            })
            .unwrap_or_else(|| table.ticks.clone());
        (count, ticks, header)
    };
    let shared = shared_measures(doc, piece, &table, measure_count, losses);
    let credit = |t: &Option<String>| t.clone().filter(|t| !t.trim().is_empty());
    // PriMus's lyricist slot holds an arranger as often; it reads as the
    // lyricist.
    let credits = Credits {
        subtitle: credit(&header.subtitle),
        lyricist: credit(&header.lyricist),
        arranger: None,
        copyright: credit(&header.copyright),
    };
    let braces: Vec<(usize, usize)> = doc
        .piece_staff_groups(piece)
        .map(|g| g.braces.into_iter().filter(|(a, b)| a < b).collect())
        .unwrap_or_default();

    // The piece's staves, as document-wide instrument indices.
    let staves = doc
        .piece_instruments(piece)
        .unwrap_or(0..doc.instrument_count());
    let mut staff_voices: Vec<Vec<usize>> = vec![Vec::new(); staves.len()];
    for &v in voices {
        if let Some(staff) = doc.voice_instrument(v).filter(|&s| s < staves.len()) {
            staff_voices[staff].push(v);
        }
    }

    // Every staff with voices as a part, with its staff index.
    let mut parts: Vec<(usize, Part)> = Vec::new();
    for (staff, voices) in staff_voices.iter().enumerate() {
        if voices.is_empty() {
            continue;
        }
        // Texts above the score belong to the top part.
        let top = parts.is_empty();
        let mut measures: Vec<Measure> = shared
            .iter()
            .enumerate()
            .map(|(m, s)| Measure {
                directions: s
                    .texts
                    .iter()
                    .filter(|(on, _)| on.map_or(top, |on| on == staff))
                    .map(|(_, d)| d.clone())
                    .collect(),
                rehearsal_mark: s.rehearsal_mark.clone(),
                clef_changes: Vec::new(),
                number: m as u32 + 1,
                attributes: s.attributes.clone(),
                voices: Vec::new(),
                barline: s.barline.clone(),
                navigation: s.navigation.clone(),
            })
            .collect();
        let global = staves.start + staff;
        let instrument = instrument(doc, global);
        // PriMus stores the score's (sounding) key; the model's is the
        // written one.
        for m in &mut measures {
            if let Some(key) = &mut m.attributes.key_signature {
                *key = instrument.transposition.written_key(*key);
            }
        }
        if let Some(first) = measures.first_mut() {
            let clef = doc.instrument_clef(global);
            if let Some(loss) = clef.and_then(clef_loss) {
                losses.note(loss);
            }
            first.attributes.clef = clef.map(clef_from_primus);
        }
        for change in doc.instrument_clef_changes(global).unwrap_or_default() {
            if let Some(m) = measures.get_mut(change.measure as usize) {
                if let Some(loss) = clef_loss(change.clef) {
                    losses.note(loss);
                }
                let clef = clef_from_primus(change.clef);
                if change.tick == 0 {
                    m.attributes.clef = Some(clef);
                } else {
                    m.clef_changes.push(ClefChange {
                        staff: 0,
                        position: f64::from(change.tick) / f64::from(TICKS_PER_QUARTER),
                        clef,
                    });
                }
            }
        }
        for m in measures.iter_mut() {
            m.clef_changes
                .sort_by(|a, b| a.position.total_cmp(&b.position));
        }
        // A tablature staff's open strings, lowest first in PriMus.
        let tuning: Vec<scores_core::Pitch> = doc
            .instrument_strings(global)
            .unwrap_or_default()
            .iter()
            .rev()
            .map(|&p| scores_core::Pitch::from_midi_number(i32::from(p), false))
            .collect();

        let mut number = 0u8;
        for (k, &v) in voices.iter().enumerate() {
            let Some(mut by_measure) = read_voice(doc, v, measure_count, losses) else {
                continue;
            };
            // With several voices on a staff, PriMus points the first
            // one's stems up and the others' down by itself.
            let several = voices.len() > 1;
            let stem = match doc.voice_stems(v) {
                Some(VoiceStems::Up) if !(several && k == 0) => Some(Stem::Up),
                Some(VoiceStems::Down) if !(several && k > 0) => Some(Stem::Down),
                _ => None,
            };
            if stem.is_some() {
                let events = by_measure.events.iter_mut().flatten();
                for note in events.filter_map(|e| e.notes_mut().first_mut()) {
                    note.stem = stem;
                }
            }
            let has_content = by_measure.events.iter().any(|e| !e.is_empty());
            // A staff's further voices are only kept where they have notes.
            if k > 0 && !has_content {
                continue;
            }
            number += 1;
            for (m, events) in by_measure.events.into_iter().enumerate() {
                let events = if events.is_empty() && k == 0 {
                    let ticks = measure_ticks.get(m).copied().unwrap_or(0);
                    rest_durations_filling(ticks)
                        .into_iter()
                        .map(|d| Event::Rest(Rest::new(d)))
                        .collect()
                } else {
                    events
                };
                measures[m].voices.push(Voice {
                    staff: 0,
                    number,
                    events,
                });
            }
            for (m, directions) in by_measure.directions.into_iter().enumerate() {
                measures[m].directions.extend(directions);
                measures[m]
                    .directions
                    .sort_by(|a, b| a.position.total_cmp(&b.position));
            }
            for m in by_measure.segno {
                if !measures[m].navigation.contains(&Navigation::Segno) {
                    measures[m].navigation.insert(0, Navigation::Segno);
                }
            }
        }
        let names = doc.instrument_names(global).unwrap_or_default();
        let named = |n: String| Some(n).filter(|n| !n.trim().is_empty());
        let short_name = named(names.short);
        let name = named(names.long);
        parts.push((
            staff,
            Part {
                capo: 0,
                tuning,
                staves: 1,
                short_name,
                id: String::new(),
                name,
                measures,
                instrument,
            },
        ));
    }
    let mut parts = join_grand_staves(parts, &braces);
    for (i, part) in parts.iter_mut().enumerate() {
        part.id = format!("P{}", i + 1);
    }

    Ok(Score {
        pieces: Vec::new(),
        credits,
        title: header
            .title
            .or_else(|| doc.title().filter(|_| piece == 0))
            .filter(|t| !t.is_empty()),
        composer: header.composer.filter(|t| !t.is_empty()),
        parts,
    })
}

/// The staves of each brace (a grand staff, inclusive staff ranges) joined
/// into one part ([`Part::from_staves`]).
fn join_grand_staves(staves: Vec<(usize, Part)>, braces: &[(usize, usize)]) -> Vec<Part> {
    let mut groups: Vec<Vec<Part>> = Vec::new();
    // The brace the last group was opened for, if any.
    let mut open: Option<(usize, usize)> = None;
    for (staff, part) in staves {
        match groups.last_mut() {
            Some(group) if open.is_some_and(|(_, last)| staff <= last) => group.push(part),
            _ => {
                open = braces
                    .iter()
                    .copied()
                    .find(|&(a, b)| a <= staff && staff <= b);
                groups.push(vec![part]);
            }
        }
    }
    groups.into_iter().map(Part::from_staves).collect()
}

/// Staff `staff`'s General MIDI program (none on a drum staff, which plays
/// on the percussion channel) and transposition.
fn instrument(doc: &PriDocument, staff: usize) -> Instrument {
    let midi = doc.instrument_midi(staff);
    let transposition = doc
        .instrument_transposition(staff)
        .filter(|&t| t != PriTransposition::NONE)
        .map_or_else(Transposition::default, |t| Transposition {
            diatonic: t.steps,
            chromatic: t.semitones() as i8,
        });
    Instrument {
        midi_program: midi.filter(|m| m.channel != 9).map(|m| m.program),
        transposition,
    }
}

/// What every staff of a measure shares: its signatures and tempo, its
/// barline, repeats and endings, and navigation marks.
struct Shared {
    attributes: MeasureAttributes,
    barline: Barline,
    navigation: Vec<Navigation>,
    /// Free texts, with the staff they belong to (`None`: above the
    /// score, for the top staff).
    texts: Vec<(Option<usize>, Direction)>,
    rehearsal_mark: Option<String>,
}

/// A piece's measure table: the first piece's read field by field (as
/// far as each decodes), a later one's as a whole.
#[derive(Default)]
struct PieceTable {
    times: Vec<PriTimeSignature>,
    keys: Vec<i8>,
    barlines: Vec<PriBarline>,
    ticks: Vec<u32>,
    rehearsal_marks: Vec<primus_scores::measures::RehearsalMark>,
    repeat_endings: Vec<primus_scores::measures::RepeatEnding>,
    texts: Vec<primus_scores::measures::MeasureText>,
}

impl PieceTable {
    fn read(doc: &PriDocument, piece: usize) -> Self {
        if piece == 0 {
            return Self {
                times: doc.time_signatures().unwrap_or_default(),
                keys: doc.key_signatures().unwrap_or_default(),
                barlines: doc.barlines().unwrap_or_default(),
                ticks: Vec::new(),
                rehearsal_marks: doc.rehearsal_marks().unwrap_or_default(),
                repeat_endings: doc.repeat_endings().unwrap_or_default(),
                texts: doc.measure_texts().unwrap_or_default(),
            };
        }
        let Some(table) = doc.piece_measure_table(piece) else {
            return Self::default();
        };
        Self {
            times: table.time_signatures,
            keys: table.key_signatures,
            barlines: table.barlines,
            ticks: table.ticks,
            rehearsal_marks: table.rehearsal_marks,
            repeat_endings: table.repeat_endings.unwrap_or_default(),
            texts: table.texts,
        }
    }
}

fn shared_measures(
    doc: &PriDocument,
    piece: usize,
    table: &PieceTable,
    count: usize,
    losses: &mut LossReport,
) -> Vec<Shared> {
    let times = &table.times;
    let keys = &table.keys;
    let barlines = &table.barlines;
    let mut out: Vec<Shared> = (0..count)
        .map(|_| Shared {
            attributes: MeasureAttributes::default(),
            barline: Barline::default(),
            navigation: Vec::new(),
            texts: Vec::new(),
            rehearsal_mark: None,
        })
        .collect();
    for mark in &table.rehearsal_marks {
        if let Some(shared) = out.get_mut(mark.measure) {
            shared.rehearsal_mark = Some(mark.label.clone());
        }
    }

    let (mut last_time, mut last_key) = (None, None);
    for (m, shared) in out.iter_mut().enumerate() {
        if let Some(t) = times.get(m) {
            let time = time_signature_from_primus(t);
            if last_time != Some(time) {
                if matches!(t.style, TimeStyle::Other(_)) {
                    losses.note("unknown time signature styles, read as numbers");
                }
                shared.attributes.time_signature = Some(time);
                last_time = Some(time);
            }
        }
        if let Some(&fifths) = keys.get(m)
            && last_key != Some(fifths)
        {
            shared.attributes.key_signature = Some(KeySignature {
                fifths,
                mode: Mode::Major,
            });
            last_key = Some(fifths);
        }
    }
    if let Some(first) = out.first_mut() {
        first.attributes.tempo = doc.piece_tempo(piece).map(|t| Tempo {
            bpm: t.bpm() as f32,
        });
    }
    for mark in doc.piece_tempo_marks(piece).unwrap_or_default() {
        if let (Some(shared), Some(tempo)) = (out.get_mut(mark.measure), mark.tempo()) {
            shared.attributes.tempo = Some(Tempo {
                bpm: tempo.bpm() as f32,
            });
        }
    }

    for (m, &barline) in barlines.iter().enumerate().take(count) {
        out[m].barline.kind = barline_kind_from_primus(barline);
        let (ends, starts) = match barline {
            PriBarline::RepeatEnd => (true, false),
            PriBarline::RepeatStart => (false, true),
            PriBarline::RepeatEndStart | PriBarline::RepeatEndStartHeavy => (true, true),
            _ => (false, false),
        };
        if ends {
            out[m].barline.repeat_end = Some(2);
        }
        if starts && let Some(next) = out.get_mut(m + 1) {
            next.barline.repeat_start = true;
        }
    }
    for ending in &table.repeat_endings {
        let numbers = ending_numbers(&ending.text);
        let first = usize::from(ending.first);
        if numbers.is_empty() || ending.last < ending.first || first >= count {
            if first < count && !ending.text.trim().is_empty() {
                losses.note("endings without a pass number");
            }
            continue;
        }
        out[first].barline.ending = Some(Ending {
            numbers,
            measures: u32::from(ending.last - ending.first) + 1,
            closed: !ending.open,
        });
    }
    for text in &table.texts {
        let Some(shared) = out.get_mut(text.measure) else {
            continue;
        };
        match navigation_from_text(&text.text) {
            Some(nav) => {
                if !shared.navigation.contains(&nav) {
                    shared.navigation.push(nav);
                }
            }
            // A free text sits at the measure's start; its x is layout,
            // not time.
            None if !text.text.trim().is_empty() => shared.texts.push((
                text.staff,
                Direction {
                    staff: 0,
                    position: 0.0,
                    text: text.text.trim().to_string(),
                    placement: if text.y < 0 {
                        Placement::Above
                    } else {
                        Placement::Below
                    },
                },
            )),
            None => {}
        }
    }
    out
}

fn is_grace_event(event: &Event) -> bool {
    match event {
        Event::Note(n) => n.grace,
        Event::Chord(notes) => notes.first().is_some_and(|n| n.grace),
        Event::Rest(_) => false,
    }
}

/// One voice's events, per measure, and the measures a segno symbol is in.
struct VoiceContent {
    events: Vec<Vec<Event>>,
    segno: Vec<usize>,
    /// Texts attached to notes, per measure.
    directions: Vec<Vec<Direction>>,
}

/// An element of a voice's `ELST`: a note or chord (a range of
/// `voice_notes`), or a rest (an index into `voice_rests`).
enum Record {
    Notes(std::ops::Range<usize>),
    Rest(usize),
}

fn read_voice(
    doc: &PriDocument,
    v: usize,
    measure_count: usize,
    losses: &mut LossReport,
) -> Option<VoiceContent> {
    let notes = doc.voice_notes(v)?;
    let rests = doc.voice_rests(v).unwrap_or_default();

    // Chord tones are consecutive and share their record's identity.
    let mut records: Vec<(usize, Option<usize>, Record)> = Vec::new();
    let mut i = 0;
    while i < notes.len() {
        let mut j = i + 1;
        while j < notes.len()
            && notes[i].identity.is_some()
            && notes[j].identity == notes[i].identity
        {
            j += 1;
        }
        records.push((notes[i].offset, notes[i].measure, Record::Notes(i..j)));
        i = j;
    }
    for (r, rest) in rests.iter().enumerate() {
        records.push((rest.offset, rest.measure, Record::Rest(r)));
    }
    records.sort_by_key(|(offset, ..)| *offset);

    let symbols: HashMap<usize, _> = doc
        .voice_note_symbols(v)
        .unwrap_or_default()
        .into_iter()
        .collect();
    let chords: HashMap<usize, _> = doc
        .voice_chord_symbols(v)
        .unwrap_or_default()
        .into_iter()
        .collect();
    let tremolos: HashMap<usize, _> = doc
        .voice_tremolos(v)
        .unwrap_or_default()
        .into_iter()
        .collect();
    let graces: HashMap<usize, _> = doc
        .voice_grace_notes(v)
        .unwrap_or_default()
        .into_iter()
        .collect();
    let rest_symbols: HashMap<usize, _> = doc
        .voice_rest_symbols(v)
        .unwrap_or_default()
        .into_iter()
        .collect();
    let rest_chords: HashMap<usize, _> = doc
        .voice_rest_chord_symbols(v)
        .unwrap_or_default()
        .into_iter()
        .collect();
    let displays: HashMap<usize, _> = doc
        .voice_note_display(v)
        .unwrap_or_default()
        .into_iter()
        .collect();
    // Glissandos, by the note they start at; each runs to the next note.
    let glissandos: HashMap<usize, SpannerKind> = doc
        .voice_note_graphics(v)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(n, graphics)| {
            let g = graphics.iter().find(|g| g.is_glissando())?;
            let wavy = matches!(g.line, LineShape::Wave | LineShape::HorizontalWave);
            Some((n, SpannerKind::Glissando { wavy }))
        })
        .collect();
    let mut open_glissando: Option<SpannerKind> = None;
    // Whether the last note began a two-note tremolo (its partner is next).
    let mut tremolo_partner = false;
    let lyrics: HashMap<usize, _> = doc
        .voice_lyrics(v)
        .unwrap_or_default()
        .into_iter()
        .collect();
    let verse_labels: HashMap<usize, _> = doc
        .voice_verse_labels(v)
        .unwrap_or_default()
        .into_iter()
        .collect();
    let note_texts: HashMap<usize, _> = doc
        .voice_note_texts(v)
        .unwrap_or_default()
        .into_iter()
        .collect();
    // Whether each verse's last syllable went on with a hyphen.
    let mut word_goes_on: Vec<bool> = Vec::new();
    let ties = tie_flags(doc, v, &notes);
    // A tablature staff's notes: string (`0` the lowest) and fret.
    let tabs = doc.voice_tablature(v).unwrap_or_default();
    let strings = doc
        .voice_instrument(v)
        .and_then(|staff| doc.instrument_strings(staff))
        .map_or(0, |s| s.len());
    let (wedges, slurs, mut lines) = spans(doc, v, &notes, losses);
    note_extra_losses(doc, v, losses);

    let mut content = VoiceContent {
        events: vec![Vec::new(); measure_count],
        segno: Vec::new(),
        directions: vec![Vec::new(); measure_count],
    };
    let mut measure = 0;
    for (_, record_measure, record) in records {
        if let Some(m) = record_measure {
            measure = m;
        }
        if measure >= measure_count {
            continue;
        }
        let event = match record {
            Record::Rest(r) => {
                let rest = &rests[r];
                let ticks = rest
                    .duration_ticks
                    .or(rest.duration_sixteenths.map(|s| u32::from(s) * 240));
                let mut out = Rest::new(ticks.map_or_else(Duration::default, |t| {
                    let duration = duration_from_ticks(t, None);
                    if let Some(loss) = duration_loss(t, None, duration) {
                        losses.note(loss);
                    }
                    duration
                }));
                let symbols: &[primus_scores::NoteSymbol] =
                    rest_symbols.get(&r).map_or(&[], Vec::as_slice);
                let marks = marks_from_symbols(symbols);
                out.fermata = marks.fermata;
                out.articulations = marks.articulations;
                out.dynamic = marks.dynamic;
                losses.note_n("ornaments on rests", marks.ornaments.len());
                losses.note_n("technical on rests", marks.technical.len());
                losses.note_n("pedal on rests", marks.pedal.len());
                for symbol in symbols {
                    if let Some(loss) = symbol_loss(symbol.kind) {
                        losses.note(loss);
                    }
                }
                out.chord_symbol = rest_chords
                    .get(&r)
                    .and_then(|c| chord_symbol_reporting(c, losses));
                Event::Rest(out)
            }
            Record::Notes(range) => {
                let first = &notes[range.start];
                let ticks = first
                    .duration_ticks
                    .or(first.duration_sixteenths.map(|s| u32::from(s) * 240));
                let duration = ticks.map_or_else(Duration::default, |t| {
                    let duration = duration_from_ticks(t, first.tuplet_marker);
                    if let Some(loss) = duration_loss(t, first.tuplet_marker, duration) {
                        losses.note(loss);
                    }
                    duration
                });
                let grace = graces.get(&range.start);
                let display = displays.get(&range.start);
                let cue = display.is_some_and(|d| d.cue);
                let mut tones: Vec<Note> = range
                    .clone()
                    .map(|n| {
                        let tab = tabs.get(n).copied().flatten();
                        // A tablature note's staff step is its line, not
                        // its spelling.
                        let pitch = match tab {
                            Some(_) => scores_core::Pitch::from_midi_number(
                                i32::from(notes[n].pitch),
                                false,
                            ),
                            None => pitch(&notes[n]),
                        };
                        let mut note = Note::new(pitch, duration, ties[n]);
                        note.grace = grace.is_some();
                        note.grace_slash = grace.is_some_and(|g| g.slashed);
                        note.cue = cue;
                        if matches!(notes[n].notehead, NoteHead::Other(_)) {
                            losses.note("noteheads without a model counterpart");
                        }
                        note.notehead = notehead_from_primus(notes[n].notehead);
                        note.tab = tab.and_then(|t| {
                            Some(TabPosition {
                                string: u8::try_from(strings.checked_sub(usize::from(t.string))?)
                                    .ok()?,
                                fret: t.fret,
                            })
                        });
                        note
                    })
                    .collect();
                let head = &mut tones[0];
                if let Some(symbols) = symbols.get(&range.start) {
                    for symbol in symbols {
                        if let Some(loss) = symbol_loss(symbol.kind) {
                            losses.note(loss);
                        }
                    }
                    let marks = marks_from_symbols(symbols);
                    head.dynamic = marks.dynamic;
                    head.articulations = marks.articulations;
                    head.ornaments = marks.ornaments;
                    head.fermata = marks.fermata;
                    head.technical = marks.technical;
                    head.spanners.extend(marks.pedal);
                    if marks.segno {
                        content.segno.push(measure);
                    }
                }
                match tremolos.get(&range.start) {
                    Some(tremolo) if !tremolo.alternating => {
                        head.ornaments.push(Ornament::Tremolo(tremolo.strokes));
                    }
                    // PriMus marks both notes; the model the first.
                    Some(tremolo) => {
                        if !tremolo_partner {
                            head.ornaments.push(Ornament::TremoloPair(tremolo.strokes));
                        }
                        tremolo_partner = !tremolo_partner;
                    }
                    None => tremolo_partner = false,
                }
                head.beam = display.and_then(|d| d.beam).map(|b| match b {
                    BeamMark::Start => Beam::Begin,
                    BeamMark::End => Beam::End,
                    BeamMark::Unbeamed => Beam::Unbeamed,
                });
                head.arpeggio = display.and_then(|d| d.arpeggio).map(|a| match a {
                    primus_scores::notes::Arpeggio::Plain => Arpeggio::Plain,
                    primus_scores::notes::Arpeggio::Up => Arpeggio::Up,
                    primus_scores::notes::Arpeggio::Down => Arpeggio::Down,
                });
                if let Some(kind) = open_glissando.take() {
                    head.spanners.push(Spanner::stop(kind));
                }
                head.spanners
                    .extend(lines.remove(&range.start).unwrap_or_default());
                if let Some(kind) = glissandos.get(&range.start) {
                    head.spanners.push(Spanner::start(kind.clone()));
                    open_glissando = Some(kind.clone());
                }
                head.chord_symbol = chords
                    .get(&range.start)
                    .and_then(|c| chord_symbol_reporting(c, losses));
                head.wedge = wedges.get(&range.start).copied();
                if let Some(&(slur, style)) = slurs.get(&range.start) {
                    head.slur = slur;
                    head.slur_style = style;
                }
                let labels = verse_labels.get(&range.start);
                for (k, line) in lyrics.get(&range.start).into_iter().flatten().enumerate() {
                    if word_goes_on.len() <= k {
                        word_goes_on.resize(k + 1, false);
                    }
                    // An empty syllable is a held one's continuation.
                    if line.text.trim().is_empty() {
                        continue;
                    }
                    let continues = line.connector == LyricConnector::Hyphen;
                    head.lyrics.push(Lyric {
                        verse: u8::try_from(k + 1).unwrap_or(u8::MAX),
                        text: line.text.trim().to_string(),
                        syllabic: Syllabic::after(word_goes_on[k], continues),
                        extend: line.connector == LyricConnector::Extender,
                        label: labels
                            .and_then(|l| l.get(k))
                            .map(|l| l.trim().to_string())
                            .filter(|l| !l.is_empty()),
                    });
                    word_goes_on[k] = continues;
                }
                if let Some(texts) = note_texts.get(&range.start) {
                    // Where the note starts: after the measure's timed
                    // events so far.
                    let position: f64 = content.events[measure]
                        .iter()
                        .filter(|e| !is_grace_event(e))
                        .map(|e| e.duration().quarter_length())
                        .sum();
                    for text in texts.iter().filter(|t| !t.text.trim().is_empty()) {
                        content.directions[measure].push(Direction {
                            staff: 0,
                            position,
                            text: text.text.trim().to_string(),
                            placement: if text.y < 0 {
                                Placement::Above
                            } else {
                                Placement::Below
                            },
                        });
                    }
                }
                if tones.len() == 1 {
                    Event::Note(tones.pop().unwrap())
                } else {
                    Event::Chord(tones)
                }
            }
        };
        content.events[measure].push(event);
    }
    continue_beams(&mut content.events);
    Some(content)
}

/// Marks the notes between a hand-made beam's first and last note (PriMus
/// marks only those two) as inside it.
fn continue_beams(measures: &mut [Vec<Event>]) {
    let mut open = false;
    for event in measures.iter_mut().flatten() {
        let Some(note) = event.notes_mut().first_mut() else {
            continue;
        };
        match note.beam {
            Some(Beam::Begin) => open = true,
            Some(Beam::End | Beam::Unbeamed) => open = false,
            Some(Beam::Continue) => {}
            None if open && !note.grace => note.beam = Some(Beam::Continue),
            None => {}
        }
    }
}

fn pitch(note: &DecodedNote) -> scores_core::Pitch {
    match (note.staff_step, note.alteration) {
        (Some(step), Some(alteration)) if !note.percussion => {
            pitch_from_staff_step(step, alteration)
        }
        _ => scores_core::Pitch::from_midi_number(i32::from(note.pitch), false),
    }
}

/// A PriMus chord symbol in the model's terms, noting one it can't name.
fn chord_symbol_reporting(
    chord: &primus_scores::ChordSymbol,
    losses: &mut LossReport,
) -> Option<ChordSymbol> {
    let symbol = ChordSymbol::parse(&chord.name());
    if symbol.is_none() {
        losses.note("unreadable chord symbols");
    }
    symbol
}

/// Notes in `losses` what voice `v` attaches to its notes and rests that
/// the reader has no place for: lyrics, texts, glissandos and bends, cue
/// notes, arpeggios and clusters.
fn note_extra_losses(doc: &PriDocument, v: usize, losses: &mut LossReport) {
    let syllables = |lines: Vec<(usize, Vec<primus_scores::LyricLine>)>| {
        lines
            .iter()
            .flat_map(|(_, verses)| verses)
            .filter(|line| !line.text.trim().is_empty())
            .count()
    };
    losses.note_n(
        "lyrics on rests",
        syllables(doc.voice_rest_lyrics(v).unwrap_or_default()),
    );
    for (_, graphics) in doc.voice_note_graphics(v).unwrap_or_default() {
        for graphic in graphics {
            if !graphic.is_glissando() && graphic.bend.is_some() {
                losses.note("bends");
            }
        }
    }
    for (_, display) in doc.voice_note_display(v).unwrap_or_default() {
        if display.cluster {
            losses.note("clusters");
        }
    }
}

/// Each note's tie, from the voice's `TIES` chunk (what PriMus draws),
/// or else from the notes' own tie flags.
fn tie_flags(doc: &PriDocument, v: usize, notes: &[DecodedNote]) -> Vec<Tie> {
    let mut starts = vec![false; notes.len()];
    let mut stops = vec![false; notes.len()];
    match doc.voice_ties(v) {
        Some(ties) => {
            for tie in ties {
                let (Some(start), Some(end)) = (tie.start_note, tie.end_note) else {
                    continue;
                };
                let tones: Vec<(usize, usize)> = if tie.tones.is_empty() {
                    vec![(0, 0)]
                } else {
                    tie.tones
                        .iter()
                        .map(|t| (usize::from(t.start_tone), usize::from(t.end_tone)))
                        .collect()
                };
                for (s, e) in tones {
                    let (s, e) = (start + s, end + e);
                    if s < notes.len() && e < notes.len() {
                        starts[s] = true;
                        stops[e] = true;
                    }
                }
            }
        }
        None => {
            for (i, note) in notes.iter().enumerate() {
                if note.tied_to_next == Some(true)
                    && let Some(j) = (i + 1..notes.len()).find(|&j| {
                        notes[j].pitch == note.pitch && notes[j].identity != note.identity
                    })
                {
                    starts[i] = true;
                    stops[j] = true;
                }
            }
        }
    }
    starts
        .into_iter()
        .zip(stops)
        .map(|(start, stop)| match (start, stop) {
            (true, true) => Tie::StartStop,
            (true, false) => Tie::Start,
            (false, true) => Tie::Stop,
            (false, false) => Tie::None,
        })
        .collect()
}

/// Hairpins, slurs (with their style) and lines, by note index.
type SpanMarks = (
    HashMap<usize, Wedge>,
    HashMap<usize, (Slur, LineStyle)>,
    HashMap<usize, Vec<Spanner>>,
);

/// Hairpin, slur and line (ottava, pedal bracket, continuation and
/// note-to-note line) starts and ends, by the index of their note's first
/// tone.
fn spans(doc: &PriDocument, v: usize, notes: &[DecodedNote], losses: &mut LossReport) -> SpanMarks {
    let by_identity: HashMap<u32, usize> = notes
        .iter()
        .enumerate()
        .rev()
        .filter_map(|(i, n)| Some((n.identity?, i)))
        .collect();
    let mut out = HashMap::new();
    let mut slurs: HashMap<usize, (Slur, LineStyle)> = HashMap::new();
    let mut lines: HashMap<usize, Vec<Spanner>> = HashMap::new();
    for entry in doc.voice_span_entries(v).unwrap_or_default() {
        let hairpin = match entry {
            SpanEntry::Hairpin(hairpin) => hairpin,
            other => {
                let line_style = |line: Option<SlurLine>| match line {
                    Some(SlurLine::Dotted) => LineStyle::Dotted,
                    Some(SlurLine::Dashed) => LineStyle::Dashed,
                    _ => LineStyle::Solid,
                };
                let kind = match other.kind() {
                    1 => other.ottava().map(|o| SpannerKind::Ottava(o.octaves)),
                    3 => other.horizontal_line().map(|l| SpannerKind::Line {
                        style: line_style(Some(l.style)),
                        text: None,
                    }),
                    4 => Some(SpannerKind::Pedal { line: true }),
                    5 => other.note_line().map(|l| match l.shape {
                        LineShape::Wave => SpannerKind::Glissando { wavy: true },
                        LineShape::Straight { dashes } => SpannerKind::Line {
                            style: if dashes == 0 {
                                LineStyle::Solid
                            } else {
                                LineStyle::Dashed
                            },
                            text: None,
                        },
                        _ => SpannerKind::Line {
                            style: LineStyle::Solid,
                            text: None,
                        },
                    }),
                    _ => None,
                };
                if let Some(kind) = kind {
                    match other
                        .note_refs()
                        .and_then(|(a, b)| Some((*by_identity.get(&a)?, *by_identity.get(&b)?)))
                    {
                        Some((s, e)) => {
                            // A pedal lifted and put down again partway.
                            for lift in other.pedal_lifts().unwrap_or_default() {
                                if let Some(&at) = by_identity.get(&lift) {
                                    let marks = lines.entry(at).or_default();
                                    marks.push(Spanner::stop(kind.clone()));
                                    marks.push(Spanner::start(kind.clone()));
                                }
                            }
                            lines
                                .entry(s)
                                .or_default()
                                .push(Spanner::start(kind.clone()));
                            lines.entry(e).or_default().push(Spanner::stop(kind));
                        }
                        None => losses.note("lines between notes without their notes"),
                    }
                    continue;
                }
                // A slur (kind 0) needs two different notes.
                if other.kind() == 0
                    && let Some((start, end)) = other.note_refs()
                    && let (Some(&s), Some(&e)) = (by_identity.get(&start), by_identity.get(&end))
                    && s < e
                {
                    let style = match other.slur_line() {
                        Some(SlurLine::Dotted) => LineStyle::Dotted,
                        Some(SlurLine::Dashed) => LineStyle::Dashed,
                        _ => LineStyle::Solid,
                    };
                    for (at, starts) in [(s, true), (e, false)] {
                        let (slur, slur_style) = slurs.entry(at).or_default();
                        *slur = Slur::from_flags(slur.starts() || starts, slur.stops() || !starts);
                        // The style belongs to the slur starting here.
                        if starts {
                            *slur_style = style;
                        }
                    }
                }
                continue;
            }
        };
        let start = match hairpin.direction {
            HairpinDirection::Crescendo => Wedge::CrescendoStart,
            HairpinDirection::Decrescendo => Wedge::DiminuendoStart,
            HairpinDirection::Unknown(_) => continue,
        };
        let (Some(&s), Some(&e)) = (
            by_identity.get(&hairpin.start_note_ref),
            by_identity.get(&hairpin.end_note_ref),
        ) else {
            continue;
        };
        out.insert(s, start);
        if e != s {
            out.entry(e).or_insert(Wedge::Stop);
        }
    }
    (out, slurs, lines)
}

/// A composite meter ("3/8 + 2/8") totals its two parts (5/8), its
/// nominal measure length, over the smaller note value of the two.
fn time_signature_from_primus(t: &PriTimeSignature) -> TimeSignature {
    let mut time = TimeSignature::new(t.numerator, t.denominator);
    match t.style {
        TimeStyle::Composite {
            numerator,
            denominator,
        } => {
            if let Some(total) =
                CompositeMeter::new(&[(t.numerator, t.denominator), (numerator, denominator)])
                    .and_then(|c| c.total())
            {
                time = total;
            }
        }
        TimeStyle::Common => time.symbol = TimeSymbol::Common,
        TimeStyle::Cut => time.symbol = TimeSymbol::Cut,
        TimeStyle::Numeric | TimeStyle::Other(_) => {}
    }
    time
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::clef_from_primus;
    use scores_core::Clef;

    fn composite(n1: u8, d1: u8, n2: u8, d2: u8) -> PriTimeSignature {
        PriTimeSignature {
            numerator: n1,
            denominator: d1,
            style: TimeStyle::Composite {
                numerator: n2,
                denominator: d2,
            },
        }
    }

    #[test]
    fn composite_meters_are_summed() {
        let t = time_signature_from_primus(&composite(3, 8, 2, 8));
        assert_eq!((t.beats, t.beat_type), (5, 8));
        assert_eq!(t.composite.unwrap().groups(), [(3, 8), (2, 8)]);
        // Over the smaller value: 2/4 + 3/8 = 7/8.
        let t = time_signature_from_primus(&composite(2, 4, 3, 8));
        assert_eq!((t.beats, t.beat_type), (7, 8));
        let t = time_signature_from_primus(&PriTimeSignature::new(3, 4));
        assert_eq!((t.beats, t.beat_type), (3, 4));
    }

    #[test]
    fn every_primus_clef_has_its_own_model_clef() {
        assert_eq!(
            clef_from_primus(primus_scores::Clef::TrebleTwoOctavesDown),
            Clef::TrebleTwoOctavesDown
        );
        assert_eq!(
            clef_from_primus(primus_scores::Clef::Baritone),
            Clef::BaritoneC
        );
        assert_eq!(clef_from_primus(primus_scores::Clef::Tablature), Clef::Tab);
    }
}
