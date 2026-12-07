//! Converts a `musicxml::elements::ScorePartwise` tree into a [`Score`].
//! See the module docs in [`crate`] for what is (and isn't) mapped.

use musicxml::datatypes as dt;
use musicxml::elements as xml;
use scores_core::{
    Arpeggio, Articulation, Barline, BarlineType, Beam, ChordKind, ChordRoot, ChordSymbol, Clef,
    ClefChange, CompositeMeter, Credits, Direction, Duration, Ending, Event, Instrument,
    KeySignature, LineStyle, LossReport, Lyric, Measure, MeasureAttributes, Mode, Navigation, Note,
    NoteValue, Notehead, Ornament, Part, Pitch, Placement as Side, Rest, Result, Score,
    ScoresError, Slur, Spanner, SpannerKind, Stem, Step, Syllabic, TabPosition, Technical, Tempo,
    Tie, TimeSignature, TimeSymbol, Transposition, Tuplet, Voice, Wedge,
};
use std::collections::{BTreeMap, HashMap};

pub fn read(data: &[u8], losses: &mut LossReport) -> Result<Score> {
    let xml_score = musicxml::read_score_data_partwise(data.to_vec())
        .map_err(|e| ScoresError::Parse(format!("invalid MusicXML: {e}")))?;

    let title = xml_score
        .content
        .movement_title
        .as_ref()
        .map(|t| t.content.clone())
        .or_else(|| {
            xml_score
                .content
                .work
                .as_ref()
                .and_then(|w| w.content.work_title.as_ref().map(|t| t.content.clone()))
        });

    if let (Some(movement), Some(work)) = (
        &xml_score.content.movement_title,
        xml_score
            .content
            .work
            .as_ref()
            .and_then(|w| w.content.work_title.as_ref()),
    ) && movement.content != work.content
    {
        losses.note("work titles");
    }
    if xml_score.content.movement_number.is_some() {
        losses.note("movement numbers");
    }

    let creator_type = |c: &xml::Creator| c.attributes.r#type.as_ref().map(|t| t.0.clone());
    let composer_creator = xml_score.content.identification.as_ref().and_then(|id| {
        id.content
            .creator
            .iter()
            .position(|c| creator_type(c).as_deref() == Some("composer"))
            .or_else(|| (!id.content.creator.is_empty()).then_some(0))
    });
    let composer = xml_score
        .content
        .identification
        .as_ref()
        .and_then(|id| composer_creator.map(|index| id.content.creator[index].content.clone()));
    let mut credits = Credits::default();
    if let Some(id) = &xml_score.content.identification {
        for (index, creator) in id.content.creator.iter().enumerate() {
            let text = creator.content.trim();
            if Some(index) == composer_creator || text.is_empty() {
                continue;
            }
            let kind = creator_type(creator).map(|k| k.to_lowercase());
            let slot = match kind.as_deref() {
                Some("lyricist") => &mut credits.lyricist,
                Some("arranger") => &mut credits.arranger,
                _ => {
                    losses.note(creator_loss(kind.as_deref()));
                    continue;
                }
            };
            match slot {
                None => *slot = Some(text.to_string()),
                Some(_) => losses.note(creator_loss(kind.as_deref())),
            }
        }
        let mut rights = id
            .content
            .rights
            .iter()
            .map(|r| r.content.trim().to_string());
        credits.copyright = rights.next().filter(|r| !r.is_empty());
        losses.note_n("copyright notices", rights.count());
    }
    // Page credits: the subtitle is read; the title's and composer's
    // repeat what's above.
    for credit in &xml_score.content.credit {
        let kinds: Vec<&str> = credit
            .content
            .credit_type
            .iter()
            .map(|t| t.content.trim())
            .collect();
        if !kinds.contains(&"subtitle") {
            continue;
        }
        if let xml::CreditSubcontents::Text(text) = &credit.content.credit
            && let Some(words) = &text.credit_words
            && credits.subtitle.is_none()
        {
            credits.subtitle = Some(words.content.trim().to_string()).filter(|t| !t.is_empty());
        }
    }

    let part_infos: HashMap<String, PartInfo> = xml_score
        .content
        .part_list
        .content
        .content
        .iter()
        .filter_map(|el| match el {
            xml::PartListElement::ScorePart(sp) => {
                let mut programs = sp
                    .content
                    .midi_instrument
                    .iter()
                    .filter_map(|m| m.content.midi_program.as_ref());
                // Programs are 1-based in MusicXML.
                let midi_program = programs.next().map(|p| p.content.0.saturating_sub(1));
                losses.note_n("MIDI programs", programs.count());
                Some((
                    sp.attributes.id.0.clone(),
                    PartInfo {
                        name: Some(sp.content.part_name.content.clone()),
                        short_name: sp
                            .content
                            .part_abbreviation
                            .as_ref()
                            .map(|a| a.content.trim().to_string())
                            .filter(|a| !a.is_empty()),
                        midi_program,
                    },
                ))
            }
            _ => None,
        })
        .collect();

    let parts = xml_score
        .content
        .part
        .iter()
        .map(|part| {
            let info = part_infos
                .get(&part.attributes.id.0)
                .cloned()
                .unwrap_or_default();
            read_part(part, info, losses)
        })
        .collect();

    Ok(Score {
        pieces: Vec::new(),
        credits,
        title,
        composer,
        parts,
    })
}

/// What the part list says about a part.
#[derive(Clone, Default)]
struct PartInfo {
    name: Option<String>,
    short_name: Option<String>,
    midi_program: Option<u8>,
}

/// The loss name for a `<creator>` other than the composer, by its type.
fn creator_loss(kind: Option<&str>) -> &'static str {
    match kind.map(str::to_lowercase).as_deref() {
        Some("lyricist") => "lyricists",
        Some("arranger") => "arrangers",
        Some("poet") => "poets",
        Some("librettist") => "librettists",
        Some("translator") => "translators",
        Some("composer") => "extra composers",
        _ => "creator credits",
    }
}

#[derive(Default)]
struct PartReadState {
    divisions: f64,
    key_signature: Option<KeySignature>,
    time_signature: Option<TimeSignature>,
    /// Each staff's current clef, by staff index (`0`: the top one).
    clefs: BTreeMap<u8, Clef>,
    tempo: Option<Tempo>,
    /// The part's first `<transpose>`; the model has one per part, so a
    /// later change is ignored.
    transposition: Option<Transposition>,
    /// The most staves the part has had.
    staves: u32,
    /// A stringed instrument's tuning (highest string first) and capo.
    tuning: Vec<Pitch>,
    capo: u8,
}

/// Per-measure state for reconstructing voices from a flat `<note>`/
/// `<backup>`/`<forward>` stream: `cursor` is the current position (in
/// divisions), `last_note_start` is where the most recent non-chord note
/// began (chord notes share it instead of advancing), and each voice's own
/// reconstructed stream gets a rest inserted whenever it falls behind
/// `cursor` (e.g. after a `<backup>` that only partly rewound this voice).
/// Directions and `<harmony>` elements precede the note they apply to, so
/// they are held as `pending_*` until the next suitable event is placed.
#[derive(Default)]
struct MeasureReadState {
    cursor: i64,
    last_note_start: i64,
    voices: BTreeMap<u8, Vec<Event>>,
    voice_position: BTreeMap<u8, i64>,
    /// Each voice's staff: that of its first note or rest.
    voice_staff: BTreeMap<u8, u8>,
    /// The clefs at the measure's start, once one changed partway through.
    start_clefs: Option<BTreeMap<u8, Clef>>,
    clef_changes: Vec<ClefChange>,
    directions: Vec<Direction>,
    rehearsal_mark: Option<String>,
    last_voice: Option<u8>,
    pending_dynamic: Option<scores_core::Dynamic>,
    pending_wedge: Option<Wedge>,
    pending_chord_symbol: Option<ChordSymbol>,
    /// Lines starting (or, without an earlier note, stopping) at the next
    /// note.
    pending_spanners: Vec<Spanner>,
    navigation: Vec<Navigation>,
    barline: Barline,
    /// An `<ending type="start">` on this measure: its numbers.
    ending_start: Option<Vec<u8>>,
    /// An `<ending type="stop"/"discontinue">` on this measure: whether it
    /// is closed (`stop`).
    ending_stop: Option<bool>,
}

impl MeasureReadState {
    /// Stops a line of `kind` at the last note placed (or, if there is
    /// none yet, the next one).
    fn stop_spanner(&mut self, kind: SpannerKind) {
        let last = self
            .last_voice
            .and_then(|v| self.voices.get_mut(&v))
            .and_then(|events| {
                events
                    .iter_mut()
                    .rev()
                    .find_map(|e| e.notes_mut().first_mut())
            });
        match last {
            Some(note) => note.spanners.push(Spanner::stop(kind)),
            None => self.pending_spanners.push(Spanner::stop(kind)),
        }
    }

    fn place(&mut self, parsed: ParsedNote, divisions: f64) {
        let stream = self.voices.entry(parsed.voice).or_default();
        let position = self.voice_position.entry(parsed.voice).or_insert(0);
        let start = if parsed.is_chord {
            self.last_note_start
        } else {
            self.cursor
        };

        if !parsed.is_chord && start > *position {
            let gap_quarters = (start - *position) as f64 / divisions;
            stream.push(Event::Rest(Rest::new(
                Duration::from_quarter_length_quantized(gap_quarters),
            )));
            *position = start;
        }

        let mut event = parsed.event;
        let home = *self.voice_staff.entry(parsed.voice).or_insert(parsed.staff);
        if parsed.staff != home {
            for note in event.notes_mut() {
                note.staff = Some(parsed.staff);
            }
        }
        if let Some(n) = event.notes_mut().first_mut() {
            n.spanners.append(&mut self.pending_spanners);
        }
        match &mut event {
            Event::Note(n) => {
                if n.dynamic.is_none() {
                    n.dynamic = self.pending_dynamic.take();
                }
                if n.wedge.is_none() {
                    n.wedge = self.pending_wedge.take();
                }
            }
            Event::Rest(r) => {
                if r.dynamic.is_none() {
                    r.dynamic = self.pending_dynamic.take();
                }
                if r.wedge.is_none() {
                    r.wedge = self.pending_wedge.take();
                }
            }
            _ => {}
        }
        // A chord symbol sits over a real (non-grace) note or rest; chord
        // notes after the first can't carry one in the model.
        if !parsed.is_chord && !parsed.grace && self.pending_chord_symbol.is_some() {
            event.set_chord_symbol(self.pending_chord_symbol.take());
        }
        self.last_voice = Some(parsed.voice);

        if parsed.is_chord {
            match (stream.last_mut(), event) {
                (Some(Event::Chord(notes)), Event::Note(n)) => notes.push(n),
                (Some(Event::Note(_)), Event::Note(n)) => {
                    if let Some(Event::Note(previous)) = stream.pop() {
                        stream.push(Event::Chord(vec![previous, n]));
                    }
                }
                (_, other) => stream.push(other),
            }
        } else {
            stream.push(event);
        }

        if !parsed.is_chord {
            self.last_note_start = start;
            if !parsed.grace {
                *position += parsed.duration_divisions as i64;
                self.cursor += parsed.duration_divisions as i64;
            }
        }
    }

    fn into_measure(
        mut self,
        number: u32,
        attributes: MeasureAttributes,
        losses: &mut LossReport,
    ) -> Measure {
        // A hairpin's stop direction is often written after the measure's
        // last note rather than before the next one - end it on that note.
        if self.pending_wedge == Some(Wedge::Stop)
            && let Some(voice) = self.last_voice
            && let Some(last) = self.voices.get_mut(&voice).and_then(|s| s.last_mut())
        {
            match last {
                Event::Note(n) if n.wedge.is_none() => {
                    n.wedge = self.pending_wedge.take();
                }
                Event::Chord(notes) if notes.first().is_some_and(|n| n.wedge.is_none()) => {
                    if let Some(n) = notes.first_mut() {
                        n.wedge = self.pending_wedge.take();
                    }
                }
                Event::Rest(r) if r.wedge.is_none() => {
                    r.wedge = self.pending_wedge.take();
                }
                _ => {}
            }
        }
        // Markings after the measure's last note have nothing to attach to.
        if self.pending_dynamic.is_some() {
            losses.note("dynamics");
        }
        if self.pending_wedge.is_some() {
            losses.note("hairpins");
        }
        if self.pending_chord_symbol.is_some() {
            losses.note("chord symbols");
        }
        losses.note_n(
            "lines without a note to start at",
            self.pending_spanners.len(),
        );
        let mut voices: Vec<Voice> = self
            .voices
            .into_iter()
            .map(|(number, events)| Voice {
                staff: self.voice_staff.get(&number).copied().unwrap_or(0),
                number,
                events,
            })
            .collect();
        if voices.is_empty() {
            voices.push(Voice {
                staff: 0,
                number: 1,
                events: vec![Event::Rest(Rest::new(Duration::new(NoteValue::Whole)))],
            });
        }
        Measure {
            directions: self.directions,
            rehearsal_mark: self.rehearsal_mark,
            clef_changes: self.clef_changes,
            number,
            attributes,
            voices,
            barline: self.barline,
            navigation: self.navigation,
        }
    }
}

struct ParsedNote {
    voice: u8,
    /// The staff it is on (`0`: the top one).
    staff: u8,
    is_chord: bool,
    grace: bool,
    duration_divisions: f64,
    event: Event,
}

fn read_part(xml_part: &xml::Part, info: PartInfo, losses: &mut LossReport) -> Part {
    let mut state = PartReadState {
        divisions: 1.0,
        ..Default::default()
    };
    let mut measures = Vec::new();
    // The ending bracket currently open: its first measure's index and its
    // numbers.
    let mut open_ending: Option<(usize, Vec<u8>)> = None;

    for xml_element in &xml_part.content {
        let xml::PartElement::Measure(xml_measure) = xml_element else {
            continue;
        };

        let key_before = state.key_signature;
        let time_before = state.time_signature;
        let clefs_before = state.clefs.clone();
        let tempo_before = state.tempo;
        let mut measure_state = MeasureReadState::default();
        let mut tempo_changes = 0;

        for el in &xml_measure.content {
            match el {
                xml::MeasureElement::Attributes(attrs) => {
                    let clefs = apply_attributes(&attrs.content, &mut state, losses);
                    for (staff, clef) in clefs {
                        if measure_state.cursor > 0 {
                            // Partway through the measure: a clef change.
                            measure_state
                                .start_clefs
                                .get_or_insert_with(|| state.clefs.clone());
                            measure_state.clef_changes.push(ClefChange {
                                position: measure_state.cursor as f64 / state.divisions,
                                clef,
                                staff,
                            });
                        }
                        state.clefs.insert(staff, clef);
                    }
                }
                xml::MeasureElement::Sound(sound) => measure_state.navigation.extend(
                    apply_measure_sound(sound, &mut state, &mut tempo_changes, losses),
                ),
                xml::MeasureElement::Direction(direction) => {
                    // The visible marks and the `<sound>` of one direction
                    // usually say the same thing twice: the sound wins.
                    let mut visible = Vec::new();
                    // Text that isn't a navigation mark, and metronome marks.
                    let mut texts: Vec<String> = Vec::new();
                    // Lines starting and stopping here; pedal changes.
                    let mut starts: Vec<SpannerKind> = Vec::new();
                    let mut line_starts: Vec<SpannerKind> = Vec::new();
                    let mut stops: Vec<SpannerKind> = Vec::new();
                    let mut change_pedals: Vec<SpannerKind> = Vec::new();
                    let mut metronomes = 0;
                    for direction_type in &direction.content.direction_type {
                        match &direction_type.content {
                            xml::DirectionTypeContents::Dynamics(list) => {
                                let mut marks = list.iter().flat_map(|el| el.content.iter());
                                if let Some(d) = marks.next().and_then(dynamic_from_xml) {
                                    if measure_state.pending_dynamic.is_some() {
                                        losses.note("dynamics");
                                    }
                                    measure_state.pending_dynamic = Some(d);
                                }
                                losses.note_n("dynamics", marks.count());
                            }
                            xml::DirectionTypeContents::Wedge(wedge) => {
                                if let Some(w) = wedge_from_xml(wedge) {
                                    if measure_state.pending_wedge.is_some() {
                                        losses.note("hairpins");
                                    }
                                    measure_state.pending_wedge = Some(w);
                                }
                            }
                            xml::DirectionTypeContents::Segno(_) => visible.push(Navigation::Segno),
                            xml::DirectionTypeContents::Coda(_) => visible.push(Navigation::Coda),
                            xml::DirectionTypeContents::Words(list) => {
                                for w in list {
                                    match navigation_from_words(&w.content) {
                                        Some(n) => visible.push(n),
                                        None if !w.content.trim().is_empty() => {
                                            texts.push(w.content.trim().to_string())
                                        }
                                        None => {}
                                    }
                                }
                            }
                            xml::DirectionTypeContents::Rehearsal(marks) => {
                                for mark in marks {
                                    let mark = mark.content.trim();
                                    if mark.is_empty() {
                                        continue;
                                    }
                                    if measure_state.rehearsal_mark.is_some() {
                                        losses.note("rehearsal marks");
                                    } else {
                                        measure_state.rehearsal_mark = Some(mark.to_string());
                                    }
                                }
                            }
                            xml::DirectionTypeContents::OctaveShift(shift) => {
                                let size = shift.attributes.size.as_ref().map_or(8, |s| s.0);
                                let octaves = match size {
                                    15 => 2,
                                    22 => 3,
                                    _ => 1,
                                };
                                match shift.attributes.r#type {
                                    // Notes shifted down onto the staff: an 8va.
                                    dt::UpDownStopContinue::Down => {
                                        starts.push(SpannerKind::Ottava(octaves))
                                    }
                                    dt::UpDownStopContinue::Up => {
                                        starts.push(SpannerKind::Ottava(-octaves))
                                    }
                                    dt::UpDownStopContinue::Stop => {
                                        stops.push(SpannerKind::Ottava(octaves))
                                    }
                                    dt::UpDownStopContinue::Continue => {}
                                }
                            }
                            xml::DirectionTypeContents::Pedal(pedal) => {
                                let line = pedal.attributes.line == Some(dt::YesNo::Yes);
                                let kind = SpannerKind::Pedal { line };
                                match pedal.attributes.r#type {
                                    dt::PedalType::Start => starts.push(kind),
                                    dt::PedalType::Stop => stops.push(kind),
                                    dt::PedalType::Change => {
                                        change_pedals.push(kind);
                                    }
                                    dt::PedalType::Sostenuto => losses.note("pedals"),
                                    _ => {}
                                }
                            }
                            xml::DirectionTypeContents::Dashes(dashes) => {
                                let kind = SpannerKind::Line {
                                    style: LineStyle::Dashed,
                                    text: None,
                                };
                                match dashes.attributes.r#type {
                                    dt::StartStopContinue::Start => line_starts.push(kind),
                                    dt::StartStopContinue::Stop => stops.push(kind),
                                    dt::StartStopContinue::Continue => {}
                                }
                            }
                            xml::DirectionTypeContents::Bracket(bracket) => {
                                let style = match bracket.attributes.line_type {
                                    Some(dt::LineType::Dashed) => LineStyle::Dashed,
                                    Some(dt::LineType::Dotted) => LineStyle::Dotted,
                                    _ => LineStyle::Solid,
                                };
                                let kind = SpannerKind::Line { style, text: None };
                                match bracket.attributes.r#type {
                                    dt::StartStopContinue::Start => line_starts.push(kind),
                                    dt::StartStopContinue::Stop => stops.push(kind),
                                    dt::StartStopContinue::Continue => {}
                                }
                            }
                            xml::DirectionTypeContents::Metronome(_) => metronomes += 1,
                            other => {
                                if let Some(lost) = direction_type_loss(other) {
                                    losses.note(lost);
                                }
                            }
                        }
                    }
                    let sounded = direction.content.sound.as_ref().and_then(|sound| {
                        apply_measure_sound(sound, &mut state, &mut tempo_changes, losses)
                    });
                    // A metronome mark is read only through its `<sound>`.
                    if direction
                        .content
                        .sound
                        .as_ref()
                        .is_none_or(|s| s.attributes.tempo.is_none())
                    {
                        losses.note_n("tempo changes", metronomes);
                    }
                    match sounded {
                        // Words beside a navigation `<sound>` are its text.
                        Some(n) => {
                            measure_state.navigation.push(n);
                            texts.clear();
                        }
                        None => measure_state.navigation.extend(visible),
                    }
                    // A line's words are its text, not a direction.
                    if let Some(SpannerKind::Line { text, .. }) = line_starts.first_mut()
                        && !texts.is_empty()
                    {
                        *text = Some(texts.join(" "));
                        texts.clear();
                    }
                    starts.extend(line_starts);
                    let offset = direction
                        .content
                        .offset
                        .as_ref()
                        .map_or(0, |o| o.content.0 as i64);
                    let position =
                        ((measure_state.cursor + offset) as f64 / state.divisions).max(0.0);
                    let staff = direction.content.staff.as_ref().map_or(0, |s| {
                        s.content.0.saturating_sub(1).min(u8::MAX as u32) as u8
                    });
                    let placement = match direction.attributes.placement {
                        Some(dt::AboveBelow::Below) => Side::Below,
                        _ => Side::Above,
                    };
                    for text in texts {
                        measure_state.directions.push(Direction {
                            position,
                            text,
                            placement,
                            staff,
                        });
                    }
                    for kind in stops {
                        measure_state.stop_spanner(kind);
                    }
                    for kind in change_pedals {
                        measure_state
                            .pending_spanners
                            .push(Spanner::stop(kind.clone()));
                        measure_state.pending_spanners.push(Spanner::start(kind));
                    }
                    measure_state
                        .pending_spanners
                        .extend(starts.into_iter().map(Spanner::start));
                }
                xml::MeasureElement::Harmony(harmony) => {
                    if let Some(symbol) = chord_symbol_from_xml(harmony, losses) {
                        if measure_state.pending_chord_symbol.is_some() {
                            losses.note("chord symbols");
                        }
                        measure_state.pending_chord_symbol = Some(symbol);
                    }
                }
                xml::MeasureElement::FiguredBass(_) => losses.note("figured bass"),
                xml::MeasureElement::Barline(barline) => {
                    apply_barline(barline, &mut measure_state, losses)
                }
                xml::MeasureElement::Backup(backup) => {
                    measure_state.cursor -= backup.content.duration.content.0 as i64;
                }
                xml::MeasureElement::Forward(forward) => {
                    measure_state.cursor += forward.content.duration.content.0 as i64;
                }
                xml::MeasureElement::Note(note) => {
                    if let Some(parsed) = read_note(note, state.divisions, losses) {
                        measure_state.place(parsed, state.divisions);
                    }
                }
                _ => {}
            }
        }

        // Clefs changed partway through the measure aren't its own.
        let start_clefs = measure_state
            .start_clefs
            .take()
            .unwrap_or_else(|| state.clefs.clone());
        let changed = measures.is_empty()
            || state.key_signature != key_before
            || state.time_signature != time_before
            || start_clefs != clefs_before
            || state.tempo != tempo_before;
        let attributes = if changed {
            MeasureAttributes {
                lower_clefs: start_clefs
                    .iter()
                    .filter(|(staff, _)| **staff > 0)
                    .map(|(staff, clef)| (*staff, *clef))
                    .collect(),
                time_signature: state.time_signature,
                key_signature: state.key_signature,
                clef: start_clefs.get(&0).copied(),
                tempo: state.tempo,
            }
        } else {
            MeasureAttributes::default()
        };

        let number = xml_measure
            .attributes
            .number
            .0
            .trim()
            .parse()
            .unwrap_or((measures.len() + 1) as u32);
        let index = measures.len();
        let ending_start = measure_state.ending_start.take();
        let ending_stop = measure_state.ending_stop.take();
        measures.push(measure_state.into_measure(number, attributes, losses));

        if let Some(numbers) = ending_start {
            // A new bracket before the previous one was stopped ends that
            // one (open) on the measure before.
            if let Some((start, numbers)) = open_ending.take()
                && start < index
            {
                close_ending(&mut measures, start, index - 1, numbers, false);
            }
            open_ending = Some((index, numbers));
        }
        if let Some(closed) = ending_stop
            && let Some((start, numbers)) = open_ending.take()
        {
            close_ending(&mut measures, start, index, numbers, closed);
        }
    }
    // A bracket never stopped runs (open) to the end of the part.
    if let Some((start, numbers)) = open_ending {
        let last = measures.len() - 1;
        close_ending(&mut measures, start, last, numbers, false);
    }

    Part {
        capo: state.capo,
        tuning: std::mem::take(&mut state.tuning),
        staves: state.staves.clamp(1, u8::MAX as u32) as u8,
        short_name: info.short_name,
        id: xml_part.attributes.id.0.clone(),
        name: info.name,
        measures,
        instrument: Instrument {
            transposition: state.transposition.unwrap_or_default(),
            midi_program: info.midi_program,
        },
    }
}

/// Applies `<attributes>` to `state`, returning its clefs (by staff) for
/// the caller to place: at the measure's start or partway through.
fn apply_attributes(
    content: &xml::AttributesContents,
    state: &mut PartReadState,
    losses: &mut LossReport,
) -> Vec<(u8, Clef)> {
    let clefs = content
        .clef
        .iter()
        .map(|clef| {
            let staff = clef
                .attributes
                .number
                .as_ref()
                .map_or(0, |n| n.0.saturating_sub(1));
            (staff, clef_from_xml(clef, losses))
        })
        .collect();
    if let Some(divisions) = &content.divisions {
        state.divisions = (divisions.content.0 as f64).max(1.0);
    }
    if let Some(staves) = &content.staves {
        state.staves = state.staves.max(staves.content.0);
    }
    if let Some(key) = content.key.first() {
        match &key.content {
            xml::KeyContents::Explicit(explicit) => {
                let mode = explicit
                    .mode
                    .as_ref()
                    .map(|m| match m.content {
                        dt::Mode::Minor => Mode::Minor,
                        dt::Mode::Major | dt::Mode::None => Mode::Major,
                        dt::Mode::Ionian => Mode::Ionian,
                        dt::Mode::Dorian => Mode::Dorian,
                        dt::Mode::Phrygian => Mode::Phrygian,
                        dt::Mode::Lydian => Mode::Lydian,
                        dt::Mode::Mixolydian => Mode::Mixolydian,
                        dt::Mode::Aeolian => Mode::Aeolian,
                        dt::Mode::Locrian => Mode::Locrian,
                    })
                    .unwrap_or(Mode::Major);
                state.key_signature = Some(KeySignature {
                    fifths: explicit.fifths.content.0,
                    mode,
                });
            }
            xml::KeyContents::Relative(_) => losses.note("non-traditional key signatures"),
        }
    }
    if let Some(time) = content.time.first() {
        if time.content.beats.is_empty() {
            losses.note("unmeasured time signatures");
        } else {
            match time_from_xml(time) {
                Some(signature) => state.time_signature = Some(signature),
                None => losses.note("additive time signatures"),
            }
        }
    }
    for details in &content.staff_details {
        let mut tuning: Vec<(u8, Pitch)> = details
            .content
            .staff_tuning
            .iter()
            .map(|t| {
                let pitch = Pitch::new(
                    from_xml_step(&t.content.tuning_step.content),
                    t.content
                        .tuning_alter
                        .as_ref()
                        .map_or(0, |a| a.content.0.clamp(-3, 3) as i8),
                    t.content.tuning_octave.content.0 as i8,
                );
                (t.attributes.line.0, pitch)
            })
            .collect();
        if !tuning.is_empty() {
            // Line 1 is the lowest string; the model lists the highest first.
            tuning.sort_by_key(|(line, _)| std::cmp::Reverse(*line));
            state.tuning = tuning.into_iter().map(|(_, p)| p).collect();
        }
        if let Some(capo) = &details.content.capo {
            state.capo = u8::try_from(capo.content.0).unwrap_or(0);
        }
    }
    if let Some(transpose) = content.transpose.first() {
        let transposition = transposition_from_xml(&transpose.content);
        match state.transposition {
            None => state.transposition = Some(transposition),
            Some(first) if first != transposition => losses.note("transposition changes"),
            Some(_) => {}
        }
    }
    losses.note_n("text directions", content.directive.len());
    clefs
}

/// A `<time>`: its numbers (a composite numerator like `3+2` or several
/// beats/beat-type pairs as a composite meter) and symbol.
fn time_from_xml(time: &xml::Time) -> Option<TimeSignature> {
    let mut groups: Vec<(u8, u8)> = Vec::new();
    for pair in &time.content.beats {
        let beat_type: u8 = pair.beat_type.content.trim().parse().ok()?;
        for beats in pair.beats.content.split('+') {
            groups.push((beats.trim().parse().ok()?, beat_type));
        }
    }
    let mut signature = match groups[..] {
        [(beats, beat_type)] => TimeSignature::new(beats, beat_type),
        _ => {
            let composite = CompositeMeter::new(&groups)?;
            let mut total = composite.total()?;
            total.composite = Some(composite);
            total
        }
    };
    signature.symbol = match time.attributes.symbol {
        Some(dt::TimeSymbol::Common) => TimeSymbol::Common,
        Some(dt::TimeSymbol::Cut) => TimeSymbol::Cut,
        Some(dt::TimeSymbol::SingleNumber) => TimeSymbol::SingleNumber,
        _ => TimeSymbol::Numbers,
    };
    Some(signature)
}

/// `<octave-change>` folded into the interval; without `<diatonic>`, the
/// nearest interval of that many semitones.
fn transposition_from_xml(transpose: &xml::TransposeContents) -> Transposition {
    let octaves = transpose
        .octave_change
        .as_ref()
        .map_or(0, |o| o.content as i16);
    let chromatic = (transpose.chromatic.content.0 + 12 * octaves).clamp(-127, 127) as i8;
    match &transpose.diatonic {
        Some(diatonic) => Transposition {
            diatonic: (diatonic.content + 7 * octaves).clamp(-127, 127) as i8,
            chromatic,
        },
        None => Transposition::from_chromatic(chromatic),
    }
}

/// [`apply_sound`] within a measure, which keeps only its last tempo:
/// `tempo_changes` counts the measure's changes so far.
fn apply_measure_sound(
    sound: &xml::Sound,
    state: &mut PartReadState,
    tempo_changes: &mut u32,
    losses: &mut LossReport,
) -> Option<Navigation> {
    let before = state.tempo;
    let navigation = apply_sound(sound, state);
    if state.tempo != before {
        if *tempo_changes > 0 {
            losses.note("tempo changes");
        }
        *tempo_changes += 1;
    }
    navigation
}

/// Sets `<sound>`'s tempo on `state` and returns the navigation mark it
/// encodes, if any.
fn apply_sound(sound: &xml::Sound, state: &mut PartReadState) -> Option<Navigation> {
    if let Some(tempo) = &sound.attributes.tempo {
        let bpm = tempo.0 as f32;
        if bpm > 0.0 {
            state.tempo = Some(Tempo { bpm });
        }
    }

    let dacapo = sound.attributes.dacapo == Some(dt::YesNo::Yes);
    let dalsegno = sound.attributes.dalsegno.is_some();
    let fine = sound.attributes.fine.is_some();
    let tocoda = sound.attributes.tocoda.is_some();

    let resolved = match (dacapo, dalsegno, fine, tocoda) {
        (true, _, true, _) => Some(Navigation::DaCapoAlFine),
        (true, _, _, true) => Some(Navigation::DaCapoAlCoda),
        (true, _, false, false) => Some(Navigation::DaCapo),
        (_, true, true, _) => Some(Navigation::DalSegnoAlFine),
        (_, true, _, true) => Some(Navigation::DalSegnoAlCoda),
        (false, true, false, false) => Some(Navigation::DalSegno),
        (false, false, true, false) => Some(Navigation::Fine),
        (false, false, false, true) => Some(Navigation::ToCoda),
        _ => None,
    };
    if resolved.is_some() {
        resolved
    } else if sound.attributes.segno.is_some() {
        Some(Navigation::Segno)
    } else if sound.attributes.coda.is_some() {
        Some(Navigation::Coda)
    } else {
        None
    }
}

/// Records the bracket that started at `measures[start]` and stopped at
/// `measures[last]`.
fn close_ending(
    measures: &mut [Measure],
    start: usize,
    last: usize,
    numbers: Vec<u8>,
    closed: bool,
) {
    measures[start].barline.ending = Some(Ending {
        numbers,
        measures: (last - start + 1) as u32,
        closed,
    });
}

/// Maps a direction's text (`D.S. al Coda`, `Fine`, ...) to a navigation
/// mark, for files that write these as plain `<words>` without a `<sound>`.
fn navigation_from_words(text: &str) -> Option<Navigation> {
    let normalized = text
        .to_lowercase()
        .replace('.', "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    Some(match normalized.as_str() {
        "dc" | "da capo" => Navigation::DaCapo,
        "dc al fine" | "da capo al fine" => Navigation::DaCapoAlFine,
        "dc al coda" | "da capo al coda" => Navigation::DaCapoAlCoda,
        "ds" | "dal segno" => Navigation::DalSegno,
        "ds al fine" | "dal segno al fine" => Navigation::DalSegnoAlFine,
        "ds al coda" | "dal segno al coda" => Navigation::DalSegnoAlCoda,
        "fine" => Navigation::Fine,
        "to coda" => Navigation::ToCoda,
        "coda" => Navigation::Coda,
        "segno" => Navigation::Segno,
        _ => return None,
    })
}

/// The model's barline is the one at the *end* of the measure, so only a
/// right-hand `<barline>` sets its style (a left one typically just carries
/// a forward repeat's heavy-light). An ending bracket's start/stop is only
/// noted here; [`read_part`] pairs them up into a span.
fn apply_barline(barline: &xml::Barline, measure: &mut MeasureReadState, losses: &mut LossReport) {
    let out = &mut measure.barline;
    let is_left = barline.attributes.location == Some(dt::RightLeftMiddle::Left);
    if let Some(style) = &barline.content.bar_style {
        if !is_left {
            out.kind = barline_type_from_xml(&style.content);
        } else if style.content != dt::BarStyle::Regular
            && !(style.content == dt::BarStyle::HeavyLight && barline.content.repeat.is_some())
        {
            // Not just the look of a forward repeat.
            losses.note("barlines at the start of a measure");
        }
    }
    losses.note_n("fermatas", barline.content.fermata.len());
    if barline.content.segno.is_some() {
        losses.note("segno signs on barlines");
    }
    if barline.content.coda.is_some() {
        losses.note("coda signs on barlines");
    }
    if let Some(repeat) = &barline.content.repeat {
        match repeat.attributes.direction {
            dt::BackwardForward::Forward => out.repeat_start = true,
            dt::BackwardForward::Backward => {
                let times = repeat.attributes.times.as_ref().map(|t| t.0).unwrap_or(2);
                out.repeat_end = Some(times.max(2));
            }
        }
    }
    if let Some(ending) = &barline.content.ending {
        let numbers = ending
            .attributes
            .number
            .0
            .split(',')
            .filter_map(|n| n.trim().parse().ok())
            .collect();
        match ending.attributes.r#type {
            dt::StartStopDiscontinue::Start => measure.ending_start = Some(numbers),
            dt::StartStopDiscontinue::Stop => measure.ending_stop = Some(true),
            dt::StartStopDiscontinue::Discontinue => measure.ending_stop = Some(false),
        }
    }
}

fn barline_type_from_xml(style: &dt::BarStyle) -> BarlineType {
    match style {
        dt::BarStyle::Dashed => BarlineType::Dashed,
        dt::BarStyle::Dotted => BarlineType::Dotted,
        dt::BarStyle::Heavy => BarlineType::Heavy,
        dt::BarStyle::HeavyHeavy => BarlineType::HeavyHeavy,
        dt::BarStyle::HeavyLight => BarlineType::HeavyLight,
        dt::BarStyle::LightHeavy => BarlineType::LightHeavy,
        dt::BarStyle::LightLight => BarlineType::LightLight,
        dt::BarStyle::None => BarlineType::NoBarline,
        dt::BarStyle::Regular => BarlineType::Regular,
        dt::BarStyle::Short => BarlineType::Short,
        dt::BarStyle::Tick => BarlineType::Tick,
    }
}

fn clef_from_xml(clef: &xml::Clef, losses: &mut LossReport) -> Clef {
    let line = clef.content.line.as_ref().map(|l| l.content.0);
    let octave = clef
        .content
        .clef_octave_change
        .as_ref()
        .map_or(0, |c| c.content);
    let sign = match clef.content.sign.content {
        dt::ClefSign::G => 'G',
        dt::ClefSign::F => 'F',
        dt::ClefSign::C => 'C',
        dt::ClefSign::Percussion => return Clef::Percussion,
        dt::ClefSign::TAB => return Clef::Tab,
        dt::ClefSign::None => return Clef::Blank,
        _ => {
            losses.note("jianpu clefs, read as treble");
            return Clef::Treble;
        }
    };
    // A missing line is the sign's usual one.
    let line = line.unwrap_or(match sign {
        'G' => 2,
        'F' => 4,
        _ => 3,
    });
    let pitched = u8::try_from(line)
        .ok()
        .and_then(|line| Clef::from_sign_and_line(sign, line, 0));
    let Some(base) = pitched else {
        losses.note("sub-bass clefs and other clef lines, read as the usual line");
        let usual = match sign {
            'G' => Clef::Treble,
            'F' => Clef::Bass,
            _ => Clef::Alto,
        };
        return Clef::with_octave_change(usual, octave);
    };
    let clef = Clef::with_octave_change(base, octave);
    if clef.octave_change() != octave {
        losses.note("clef octave marks");
    }
    clef
}

/// Reads one `<note>`, whatever kind it is (normal/cue/grace). Grace notes
/// have no `<duration>` element at all (they borrow time visually, not
/// really), so they get a nominal notated duration and `grace: true`
/// instead. A cue+grace combination (vanishingly rare) is dropped.
fn read_note(note: &xml::Note, divisions: f64, losses: &mut LossReport) -> Option<ParsedNote> {
    if let xml::NoteType::Grace(grace_info) = &note.content.info
        && let xml::GraceType::Cue(_) = &grace_info.info
    {
        losses.note("cue grace notes");
        return None;
    }
    let voice = note
        .content
        .voice
        .as_ref()
        .and_then(|v| v.content.parse().ok())
        .unwrap_or(1);
    let marks = extract_notations(&note.content.notations, losses);
    let (articulations, ornaments, fermata, dynamic) = (
        marks.articulations.clone(),
        marks.ornaments.clone(),
        marks.fermata,
        marks.dynamic.clone(),
    );
    let note_type = note.content.r#type.as_ref().map(|t| &t.content);
    if let Some(lost) = note_type.and_then(note_type_loss) {
        losses.note(lost);
    }
    let lyrics = lyrics_from_xml(&note.content.lyric);
    let notehead = note
        .content
        .notehead
        .as_ref()
        .map_or(Notehead::Normal, |n| notehead_from_xml(&n.content, losses));
    let dots = note.content.dot.len();
    let tuplet = note.content.time_modification.as_ref().map(|tm| {
        (
            tm.content.actual_notes.content.0 as u8,
            tm.content.normal_notes.content.0 as u8,
        )
    });

    let (is_chord, audible, tie, duration_divisions, grace) = match &note.content.info {
        xml::NoteType::Normal(info) => (
            info.chord.is_some(),
            &info.audible,
            tie_from_xml(&info.tie),
            info.duration.content.0 as f64,
            false,
        ),
        xml::NoteType::Cue(info) => (
            info.chord.is_some(),
            &info.audible,
            Tie::None,
            info.duration.content.0 as f64,
            false,
        ),
        xml::NoteType::Grace(grace_info) => {
            let xml::GraceType::Normal(info) = &grace_info.info else {
                return None;
            };
            (
                info.chord.is_some(),
                &info.audible,
                tie_from_xml(&info.tie),
                0.0,
                true,
            )
        }
    };

    // Grace notes still carry a notated `<type>`; without one, an eighth
    // is the conventional default.
    let duration = if grace {
        match note_type {
            Some(note_type) => Duration::dotted(from_note_type_value(note_type), dots as u8),
            None => Duration::new(NoteValue::Eighth),
        }
    } else {
        let mut duration =
            xml_duration_to_model(duration_divisions / divisions, note_type, dots, tuplet);
        // A two-note tremolo's notes are drawn at twice the value they
        // take (a 2:1 time modification): the model keeps the time.
        if marks.tremolo_pair.is_some()
            && duration.tuplet
                == Some(Tuplet {
                    actual: 2,
                    normal: 1,
                })
            && let Some(shorter) = duration.base.shorter()
        {
            duration.base = shorter;
            duration.tuplet = None;
        }
        duration
    };
    let cue = matches!(note.content.info, xml::NoteType::Cue(_));
    let slash = matches!(
        &note.content.info,
        xml::NoteType::Grace(g) if g.grace.attributes.slash == Some(dt::YesNo::Yes)
    );

    let mut event = match audible {
        xml::AudibleType::Pitch(pitch) => Event::Note(Note::new(model_pitch(pitch), duration, tie)),
        xml::AudibleType::Rest(_) => Event::Rest(Rest::new(duration)),
        xml::AudibleType::Unpitched(_) => {
            losses.note("unpitched percussion notes, read as rests");
            Event::Rest(Rest::new(duration))
        }
    };
    match &mut event {
        Event::Note(n) => {
            // A chord's stem and beam are on its first note.
            if !is_chord {
                let primary = note
                    .content
                    .beam
                    .iter()
                    .find(|b| b.attributes.number.as_ref().is_none_or(|l| l.0 == 1));
                n.beam = primary.and_then(|b| match b.content {
                    dt::BeamValue::Begin => Some(Beam::Begin),
                    dt::BeamValue::Continue => Some(Beam::Continue),
                    dt::BeamValue::End => Some(Beam::End),
                    _ => None,
                });
                n.stem = note.content.stem.as_ref().and_then(|s| match s.content {
                    dt::StemValue::Up => Some(Stem::Up),
                    dt::StemValue::Down => Some(Stem::Down),
                    _ => None,
                });
            }
            n.grace = grace;
            n.grace_slash = grace && slash;
            n.cue = cue;
            n.notehead = notehead;
            n.fermata = fermata;
            n.articulations = articulations;
            n.ornaments = ornaments;
            n.dynamic = dynamic;
            n.lyrics = lyrics;
            n.slur = marks.slur;
            n.slur_style = marks.slur_style;
            n.technical = marks.technical;
            n.arpeggio = marks.arpeggio;
            n.spanners = marks.spanners;
            if let Some(TremoloEnd::Start(strokes)) = marks.tremolo_pair {
                n.ornaments.push(Ornament::TremoloPair(strokes));
            }
            n.tab = match (marks.string, marks.fret) {
                (Some(string), Some(fret)) => Some(TabPosition { string, fret }),
                (Some(string), None) => {
                    n.technical.push(Technical::StringNumber(string));
                    None
                }
                _ => None,
            };
        }
        Event::Rest(r) => {
            r.fermata = fermata;
            r.cue = cue;
            losses.note_n("lyrics", lyrics.len());
            losses.note_n("articulations", articulations.len());
            losses.note_n("ornaments", ornaments.len());
            if dynamic.is_some() {
                losses.note("dynamics");
            }
        }
        Event::Chord(_) => {}
    }

    let staff = note.content.staff.as_ref().map_or(0, |s| {
        s.content.0.saturating_sub(1).min(u8::MAX as u32) as u8
    });
    Some(ParsedNote {
        voice,
        staff,
        is_chord,
        grace,
        duration_divisions,
        event,
    })
}

/// One end of a two-note tremolo.
#[derive(Clone, Copy)]
enum TremoloEnd {
    Start(u8),
    Stop,
}

/// What a note's `<notations>` say.
#[derive(Default)]
struct NoteMarks {
    articulations: Vec<Articulation>,
    ornaments: Vec<Ornament>,
    fermata: bool,
    /// A dynamic written as a notation (rather than the usual
    /// `<direction>`).
    dynamic: Option<scores_core::Dynamic>,
    slur: Slur,
    slur_style: LineStyle,
    technical: Vec<Technical>,
    /// `<string>` and `<fret>`: where it is played, or a string number
    /// alone.
    string: Option<u8>,
    fret: Option<u8>,
    arpeggio: Option<Arpeggio>,
    /// Glissandos and slides starting or stopping here.
    spanners: Vec<Spanner>,
    tremolo_pair: Option<TremoloEnd>,
}

fn extract_notations(blocks: &[xml::Notations], losses: &mut LossReport) -> NoteMarks {
    let mut marks = NoteMarks::default();
    let (mut slur_starts, mut slur_stops) = (false, false);
    for block in blocks {
        for item in &block.content.notations {
            match item {
                xml::NotationContentTypes::Articulations(a) => {
                    marks
                        .articulations
                        .extend(a.content.iter().filter_map(articulation_from_xml));
                }
                xml::NotationContentTypes::Ornaments(o) => {
                    losses.note_n("accidental marks", o.content.accidental_mark.len());
                    for ornament in &o.content.ornaments {
                        if let xml::OrnamentType::Tremolo(t) = ornament {
                            match t.attributes.r#type {
                                Some(dt::TremoloType::Start) => {
                                    marks.tremolo_pair = Some(TremoloEnd::Start(t.content.0));
                                    continue;
                                }
                                Some(dt::TremoloType::Stop) => {
                                    marks.tremolo_pair = Some(TremoloEnd::Stop);
                                    continue;
                                }
                                _ => {}
                            }
                        }
                        marks.ornaments.extend(ornament_from_xml(ornament));
                    }
                }
                xml::NotationContentTypes::Fermata(_) => marks.fermata = true,
                xml::NotationContentTypes::Dynamics(d) => {
                    let mut dynamics = d.content.iter();
                    if marks.dynamic.is_none() {
                        marks.dynamic = dynamics.next().and_then(dynamic_from_xml);
                    }
                    losses.note_n("dynamics", dynamics.count());
                }
                xml::NotationContentTypes::Slur(slur) => match slur.attributes.r#type {
                    dt::StartStopContinue::Start => {
                        if slur_starts {
                            losses.note("nested slurs");
                        }
                        slur_starts = true;
                        marks.slur_style = match slur.attributes.line_type {
                            Some(dt::LineType::Dotted) => LineStyle::Dotted,
                            Some(dt::LineType::Dashed) => LineStyle::Dashed,
                            _ => LineStyle::Solid,
                        };
                    }
                    dt::StartStopContinue::Stop => slur_stops = true,
                    dt::StartStopContinue::Continue => {}
                },
                xml::NotationContentTypes::Glissando(g) => {
                    let wavy = g.attributes.line_type == Some(dt::LineType::Wavy);
                    marks.spanners.push(glissando_end(
                        g.attributes.r#type == dt::StartStop::Start,
                        wavy,
                    ));
                }
                xml::NotationContentTypes::Slide(slide) => {
                    let wavy = slide.attributes.line_type == Some(dt::LineType::Wavy);
                    marks.spanners.push(glissando_end(
                        slide.attributes.r#type == dt::StartStop::Start,
                        wavy,
                    ));
                }
                xml::NotationContentTypes::Technical(t) => {
                    for item in &t.content {
                        technical_from_xml(item, &mut marks, losses);
                    }
                }
                xml::NotationContentTypes::Arpeggiate(a) => {
                    marks.arpeggio = Some(match a.attributes.direction {
                        Some(dt::UpDown::Up) => Arpeggio::Up,
                        Some(dt::UpDown::Down) => Arpeggio::Down,
                        None => Arpeggio::Plain,
                    });
                }
                xml::NotationContentTypes::NonArpeggiate(_) => losses.note("non-arpeggio brackets"),
                xml::NotationContentTypes::AccidentalMark(_) => losses.note("accidental marks"),
                xml::NotationContentTypes::OtherNotation(_) => losses.note("other notations"),
                // Visual ties (the sounding `<tie>` is read) and tuplet
                // brackets (`<time-modification>` is read).
                xml::NotationContentTypes::Tied(_) | xml::NotationContentTypes::Tuplet(_) => {}
            }
        }
    }
    marks.slur = match (slur_stops, slur_starts) {
        (true, true) => Slur::StopStart,
        (false, true) => Slur::Start,
        (true, false) => Slur::Stop,
        (false, false) => Slur::None,
    };
    marks
}

fn glissando_end(start: bool, wavy: bool) -> Spanner {
    let kind = SpannerKind::Glissando { wavy };
    if start {
        Spanner::start(kind)
    } else {
        Spanner::stop(kind)
    }
}

fn technical_from_xml(
    item: &xml::TechnicalContents,
    marks: &mut NoteMarks,
    losses: &mut LossReport,
) {
    use xml::TechnicalContents as T;
    let technical = match item {
        T::UpBow(_) => Technical::UpBow,
        T::DownBow(_) => Technical::DownBow,
        T::Harmonic(_) => Technical::Harmonic,
        T::OpenString(_) => Technical::OpenString,
        T::Stopped(_) => Technical::Stopped,
        T::Fingering(f) => match f.content.trim().parse() {
            Ok(finger) => Technical::Fingering(finger),
            Err(_) => Technical::Other(f.content.trim().to_string()),
        },
        T::StringNumber(s) => {
            marks.string = Some(s.content.0);
            return;
        }
        T::Fret(f) => {
            marks.fret = u8::try_from(f.content.0).ok();
            return;
        }
        T::OtherTechnical(o) => Technical::Other(o.content.clone()),
        _ => {
            losses.note("technical marks");
            return;
        }
    };
    marks.technical.push(technical);
}

/// A note's `<lyric>`s as syllables, by verse (their `number`, else
/// their order). A lyric that only extends an earlier syllable has
/// nothing new.
fn lyrics_from_xml(lyrics: &[xml::Lyric]) -> Vec<Lyric> {
    lyrics
        .iter()
        .enumerate()
        .filter_map(|(i, lyric)| {
            let xml::LyricContents::Text(text) = &lyric.content else {
                return None;
            };
            let verse = lyric
                .attributes
                .number
                .as_ref()
                .and_then(|n| n.0.trim().parse().ok())
                .unwrap_or(i as u8 + 1);
            Some(Lyric {
                verse,
                text: text.text.content.clone(),
                syllabic: match text.syllabic.as_ref().map(|s| &s.content) {
                    Some(dt::Syllabic::Begin) => Syllabic::Begin,
                    Some(dt::Syllabic::Middle) => Syllabic::Middle,
                    Some(dt::Syllabic::End) => Syllabic::End,
                    _ => Syllabic::Single,
                },
                extend: text.extend.is_some(),
                label: None,
            })
        })
        .collect()
}

fn notehead_from_xml(value: &dt::NoteheadValue, losses: &mut LossReport) -> Notehead {
    use dt::NoteheadValue as N;
    match value {
        N::Normal => Notehead::Normal,
        N::X | N::Cross => Notehead::Cross,
        N::CircleX => Notehead::CircledCross,
        N::Diamond => Notehead::Diamond,
        N::Triangle => Notehead::Triangle,
        N::Square | N::Rectangle => Notehead::Square,
        N::Slash => Notehead::Slash,
        _ => {
            losses.note("noteheads without a model counterpart");
            Notehead::Normal
        }
    }
}

fn articulation_from_xml(t: &xml::ArticulationsType) -> Option<Articulation> {
    Some(match t {
        xml::ArticulationsType::Accent(_) => Articulation::Accent,
        xml::ArticulationsType::StrongAccent(_) => Articulation::StrongAccent,
        xml::ArticulationsType::Staccato(_) => Articulation::Staccato,
        xml::ArticulationsType::Tenuto(_) => Articulation::Tenuto,
        xml::ArticulationsType::DetachedLegato(_) => Articulation::DetachedLegato,
        xml::ArticulationsType::Staccatissimo(_) => Articulation::Staccatissimo,
        xml::ArticulationsType::Spiccato(_) => Articulation::Spiccato,
        xml::ArticulationsType::Scoop(_) => Articulation::Scoop,
        xml::ArticulationsType::Plop(_) => Articulation::Plop,
        xml::ArticulationsType::Doit(_) => Articulation::Doit,
        xml::ArticulationsType::Falloff(_) => Articulation::Falloff,
        xml::ArticulationsType::BreathMark(_) => Articulation::BreathMark,
        xml::ArticulationsType::Caesura(_) => Articulation::Caesura,
        xml::ArticulationsType::Stress(_) => Articulation::Stress,
        xml::ArticulationsType::Unstress(_) => Articulation::Unstress,
        xml::ArticulationsType::SoftAccent(_) => Articulation::SoftAccent,
        xml::ArticulationsType::OtherArticulation(o) => Articulation::Other(o.content.clone()),
    })
}

fn ornament_from_xml(t: &xml::OrnamentType) -> Option<Ornament> {
    Some(match t {
        xml::OrnamentType::TrillMark(_) => Ornament::TrillMark,
        xml::OrnamentType::Turn(_) => Ornament::Turn,
        xml::OrnamentType::DelayedTurn(_) => Ornament::DelayedTurn,
        xml::OrnamentType::InvertedTurn(_) => Ornament::InvertedTurn,
        xml::OrnamentType::DelayedInvertedTurn(_) => Ornament::DelayedInvertedTurn,
        xml::OrnamentType::VerticalTurn(_) => Ornament::VerticalTurn,
        xml::OrnamentType::InvertedVerticalTurn(_) => Ornament::InvertedVerticalTurn,
        xml::OrnamentType::Shake(_) => Ornament::Shake,
        // Only the start of a trill line marks the note; its stop/continue
        // elements on later notes carry nothing the model tracks.
        xml::OrnamentType::WavyLine(w) => {
            if w.attributes.r#type != dt::StartStopContinue::Start {
                return None;
            }
            Ornament::WavyLine
        }
        xml::OrnamentType::Mordent(_) => Ornament::Mordent,
        xml::OrnamentType::InvertedMordent(_) => Ornament::InvertedMordent,
        xml::OrnamentType::Schleifer(_) => Ornament::Schleifer,
        xml::OrnamentType::Tremolo(t) => Ornament::Tremolo(t.content.0),
        xml::OrnamentType::Haydn(_) => Ornament::Haydn,
        xml::OrnamentType::OtherOrnament(o) => Ornament::Other(o.content.clone()),
    })
}

fn dynamic_from_xml(d: &xml::DynamicsType) -> Option<scores_core::Dynamic> {
    use scores_core::Dynamic as D;
    Some(match d {
        xml::DynamicsType::P(_) => D::P,
        xml::DynamicsType::Pp(_) => D::Pp,
        xml::DynamicsType::Ppp(_) => D::Ppp,
        xml::DynamicsType::Pppp(_) => D::Pppp,
        xml::DynamicsType::Ppppp(_) => D::Ppppp,
        xml::DynamicsType::Pppppp(_) => D::Pppppp,
        xml::DynamicsType::F(_) => D::F,
        xml::DynamicsType::Ff(_) => D::Ff,
        xml::DynamicsType::Fff(_) => D::Fff,
        xml::DynamicsType::Ffff(_) => D::Ffff,
        xml::DynamicsType::Fffff(_) => D::Fffff,
        xml::DynamicsType::Ffffff(_) => D::Ffffff,
        xml::DynamicsType::Mp(_) => D::Mp,
        xml::DynamicsType::Mf(_) => D::Mf,
        xml::DynamicsType::Sf(_) => D::Sf,
        xml::DynamicsType::Sfp(_) => D::Sfp,
        xml::DynamicsType::Sfpp(_) => D::Sfpp,
        xml::DynamicsType::Fp(_) => D::Fp,
        xml::DynamicsType::Rf(_) => D::Rf,
        xml::DynamicsType::Rfz(_) => D::Rfz,
        xml::DynamicsType::Sfz(_) => D::Sfz,
        xml::DynamicsType::Sffz(_) => D::Sffz,
        xml::DynamicsType::Fz(_) => D::Fz,
        xml::DynamicsType::N(_) => D::N,
        xml::DynamicsType::Pf(_) => D::Pf,
        xml::DynamicsType::Sfzp(_) => D::Sfzp,
        xml::DynamicsType::OtherDynamics(o) => D::Other(o.content.clone()),
    })
}

fn wedge_from_xml(wedge: &xml::Wedge) -> Option<Wedge> {
    match wedge.attributes.r#type {
        dt::WedgeType::Crescendo => Some(Wedge::CrescendoStart),
        dt::WedgeType::Diminuendo => Some(Wedge::DiminuendoStart),
        dt::WedgeType::Stop => Some(Wedge::Stop),
        dt::WedgeType::Continue => None,
    }
}

/// The loss name for a direction type that isn't read, if it carries
/// musical content (layout-only lines and images don't count).
fn direction_type_loss(contents: &xml::DirectionTypeContents) -> Option<&'static str> {
    use xml::DirectionTypeContents as D;
    Some(match contents {
        D::Symbol(_) => "symbols in directions",
        D::HarpPedals(_) => "harp pedal diagrams",
        D::Damp(_) | D::DampAll(_) => "damping marks",
        D::Eyeglasses(_) => "eyeglasses marks",
        D::StringMute(_) => "string mutes",
        D::Scordatura(_) => "scordaturas",
        D::PrincipalVoice(_) => "principal voice marks",
        D::Percussion(_) => "percussion pictograms",
        D::AccordionRegistration(_) => "accordion registrations",
        D::OtherDirection(_) => "text directions",
        _ => return None,
    })
}

/// Reads a `<harmony>` chord symbol. Only the first harmony-chord of a
/// stacked one is used, and a numeral/function-only (Roman numeral
/// analysis) harmony is skipped. A harmony with no root at all is the
/// "N.C." form (`<kind>none</kind>` alone). `<degree>` alterations are
/// folded into the suffix text (`7` + flat 9 = `7b9`), which becomes a
/// named [`ChordKind`] where [`ChordKind::from_suffix`] recognizes it.
fn chord_symbol_from_xml(harmony: &xml::Harmony, losses: &mut LossReport) -> Option<ChordSymbol> {
    if harmony.content.frame.is_some() {
        losses.note("chord diagrams");
    }
    let Some(chord) = harmony.content.harmony.first() else {
        return Some(ChordSymbol::no_chord());
    };
    losses.note_n("chord symbols", harmony.content.harmony.len() - 1);
    let kind_value = &chord.kind.content;
    if *kind_value == dt::KindValue::None {
        return Some(ChordSymbol::no_chord());
    }
    let Some(root) = chord.root.as_ref() else {
        losses.note(if chord.numeral.is_some() || chord.function.is_some() {
            "Roman numerals"
        } else {
            "chord symbols"
        });
        return None;
    };
    if chord.inversion.is_some() {
        losses.note("chord inversions");
    }
    let root = ChordRoot::new(
        from_xml_step(&root.content.root_step.content),
        root.content
            .root_alter
            .as_ref()
            .map(|a| a.content.0.clamp(-2, 2) as i8)
            .unwrap_or(0),
    );
    let bass = chord.bass.as_ref().map(|b| {
        ChordRoot::new(
            from_xml_step(&b.content.bass_step.content),
            b.content
                .bass_alter
                .as_ref()
                .map(|a| a.content.0.clamp(-2, 2) as i8)
                .unwrap_or(0),
        )
    });

    let text = chord.kind.attributes.text.as_ref().map(|t| t.0.as_str());
    let mut kind = chord_kind_from_xml(kind_value, text);
    if !chord.degree.is_empty() {
        let mut suffix = kind.suffix().to_string();
        for degree in &chord.degree {
            suffix.push_str(&degree_text(&degree.content));
        }
        kind = ChordKind::from_suffix(&suffix);
    }
    Some(ChordSymbol { root, kind, bass })
}

/// Maps a `kind-value` to a [`ChordKind`]. Values with no model equivalent
/// (`other`, `pedal`, the augmented-sixth/Neapolitan/Tristan names) become
/// [`ChordKind::Other`] holding the kind's display `text` if it has one.
fn chord_kind_from_xml(value: &dt::KindValue, text: Option<&str>) -> ChordKind {
    use dt::KindValue as K;
    match value {
        K::Major => ChordKind::Major,
        K::Minor => ChordKind::Minor,
        K::Augmented => ChordKind::Augmented,
        K::Diminished => ChordKind::Diminished,
        K::Dominant => ChordKind::Dominant,
        K::MajorSeventh => ChordKind::MajorSeventh,
        K::MinorSeventh => ChordKind::MinorSeventh,
        K::DiminishedSeventh => ChordKind::DiminishedSeventh,
        K::AugmentedSeventh => ChordKind::AugmentedSeventh,
        K::HalfDiminished => ChordKind::HalfDiminished,
        K::MajorMinor => ChordKind::MajorMinor,
        K::MajorSixth => ChordKind::MajorSixth,
        K::MinorSixth => ChordKind::MinorSixth,
        K::DominantNinth => ChordKind::DominantNinth,
        K::MajorNinth => ChordKind::MajorNinth,
        K::MinorNinth => ChordKind::MinorNinth,
        K::Dominant11th => ChordKind::Dominant11th,
        K::Major11th => ChordKind::Major11th,
        K::Minor11th => ChordKind::Minor11th,
        K::Dominant13th => ChordKind::Dominant13th,
        K::Major13th => ChordKind::Major13th,
        K::Minor13th => ChordKind::Minor13th,
        K::SuspendedSecond => ChordKind::SuspendedSecond,
        K::SuspendedFourth => ChordKind::SuspendedFourth,
        K::Power => ChordKind::Power,
        K::None => ChordKind::NoChord,
        K::Other => ChordKind::Other(text.unwrap_or_default().to_string()),
        K::Pedal => ChordKind::Other(text.unwrap_or("pedal").to_string()),
        K::Neapolitan => ChordKind::Other(text.unwrap_or("Neapolitan").to_string()),
        K::Italian => ChordKind::Other(text.unwrap_or("Italian").to_string()),
        K::French => ChordKind::Other(text.unwrap_or("French").to_string()),
        K::German => ChordKind::Other(text.unwrap_or("German").to_string()),
        K::Tristan => ChordKind::Other(text.unwrap_or("Tristan").to_string()),
    }
}

/// Lead-sheet text for one `<degree>`: `add` with an alteration is written
/// as just the altered degree (`b9`), without one as `add9`; `subtract` as
/// `no3`.
fn degree_text(degree: &xml::DegreeContents) -> String {
    let value = degree.degree_value.content.0;
    let alter = degree.degree_alter.content.0;
    let accidental = match alter.signum() {
        1 => "#".repeat(alter as usize),
        -1 => "b".repeat(alter.unsigned_abs() as usize),
        _ => String::new(),
    };
    match degree.degree_type.content {
        dt::DegreeTypeValue::Add if alter == 0 => format!("add{value}"),
        dt::DegreeTypeValue::Add | dt::DegreeTypeValue::Alter => format!("{accidental}{value}"),
        dt::DegreeTypeValue::Subtract => format!("no{value}"),
    }
}

/// The `<type>`/`<dot>`/`<time-modification>` elements are the source of
/// truth for notated duration. Some files omit `<type>` entirely (e.g. some
/// whole-measure rests) - fall back to quantizing the raw tick length
/// instead of assuming a particular note value.
fn xml_duration_to_model(
    quarter_length: f64,
    note_type: Option<&dt::NoteTypeValue>,
    dots: usize,
    tuplet: Option<(u8, u8)>,
) -> Duration {
    match note_type {
        Some(note_type) => Duration {
            base: from_note_type_value(note_type),
            dots: dots.min(u8::MAX as usize) as u8,
            tuplet: tuplet.map(|(actual, normal)| Tuplet { actual, normal }),
        },
        None => Duration::from_quarter_length_quantized(quarter_length),
    }
}

/// Note values outside the model's range, read as the nearest one.
fn note_type_loss(value: &dt::NoteTypeValue) -> Option<&'static str> {
    Some(match value {
        dt::NoteTypeValue::FiveHundredTwelfth => "512th notes, read as 256ths",
        dt::NoteTypeValue::OneThousandTwentyFourth => "1024th notes, read as 256ths",
        _ => return None,
    })
}

fn from_note_type_value(value: &dt::NoteTypeValue) -> NoteValue {
    match value {
        dt::NoteTypeValue::Whole => NoteValue::Whole,
        dt::NoteTypeValue::Half => NoteValue::Half,
        dt::NoteTypeValue::Quarter => NoteValue::Quarter,
        dt::NoteTypeValue::Eighth => NoteValue::Eighth,
        dt::NoteTypeValue::Sixteenth => NoteValue::Sixteenth,
        dt::NoteTypeValue::ThirtySecond => NoteValue::ThirtySecond,
        dt::NoteTypeValue::SixtyFourth => NoteValue::SixtyFourth,
        dt::NoteTypeValue::Maxima => NoteValue::Maxima,
        dt::NoteTypeValue::Long => NoteValue::Long,
        dt::NoteTypeValue::Breve => NoteValue::Breve,
        dt::NoteTypeValue::OneHundredTwentyEighth => NoteValue::OneHundredTwentyEighth,
        _ => NoteValue::TwoHundredFiftySixth,
    }
}

fn model_pitch(pitch: &xml::Pitch) -> Pitch {
    Pitch {
        step: from_xml_step(&pitch.content.step.content),
        alter: pitch
            .content
            .alter
            .as_ref()
            .map(|a| a.content.0 as i8)
            .unwrap_or(0),
        octave: pitch.content.octave.content.0 as i8,
    }
}

fn from_xml_step(step: &dt::Step) -> Step {
    match step {
        dt::Step::A => Step::A,
        dt::Step::B => Step::B,
        dt::Step::C => Step::C,
        dt::Step::D => Step::D,
        dt::Step::E => Step::E,
        dt::Step::F => Step::F,
        dt::Step::G => Step::G,
    }
}

fn tie_from_xml(ties: &[xml::Tie]) -> Tie {
    let has_start = ties
        .iter()
        .any(|t| t.attributes.r#type == dt::StartStop::Start);
    let has_stop = ties
        .iter()
        .any(|t| t.attributes.r#type == dt::StartStop::Stop);
    match (has_start, has_stop) {
        (true, true) => Tie::StartStop,
        (true, false) => Tie::Start,
        (false, true) => Tie::Stop,
        (false, false) => Tie::None,
    }
}
