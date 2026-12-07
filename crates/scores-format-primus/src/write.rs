use std::collections::BTreeSet;

use primus_scores::measures::{
    Barline as PriBarline, HeaderTexts, MeasureSpec, MeasureText, RehearsalMark, RepeatEnding,
    Tempo as PriTempo, TempoMark, TimeSignature as PriTimeSignature,
};
use primus_scores::span::{LineShape, SlurLine};
use primus_scores::writer::{
    Chord, Drums, Element, ElementRef, Grace, Measure as PriMeasure, Note as PriNote,
    Rest as PriRest, Span, Value,
};
use primus_scores::{
    ClefChange, LyricConnector, LyricLine, NoteHead, NoteSymbol, NoteText, PriError, PriFile,
    Transposition as PriTransposition, Tremolo, VoiceStems, notes::BeamMark,
};
use scores_core::{
    Arpeggio, BarlineType, Beam, Clef, Direction, Duration, Event, Feature, LineStyle, LossReport,
    Lyric, Measure, Mode, Navigation, Note, NoteValue, Ornament, Part, Placement, Result, Score,
    ScoresError, Slur, SpanEdge, Spanner, SpannerKind, SpannerType, Stem, Tie, TimeSymbol, Wedge,
    report_unwritten,
};

use crate::convert::{
    TICKS_PER_QUARTER, articulation_kinds, barline_kind_to_primus, clef_to_primus, clef_writable,
    dynamic_kind, ending_label, kind, navigation_text, notehead_to_primus, ornament_kind,
    rests_filling, staff_step_from_pitch, technical_kind, value_from_duration, windows_1252,
};

/// The document new scores are written into: PriMus Free's "Singstimme"
/// template (one treble staff, one voice), for its fonts, page layout and
/// staff settings. Further parts are copies of its staff.
const TEMPLATE: &[u8] = include_bytes!("../templates/Singstimme.pri");

/// Measures per system; PriMus reflows the systems on load.
const MEASURES_PER_SYSTEM: usize = 4;

/// Most symbols PriMus takes on one note.
const MAX_SYMBOLS: usize = 8;

/// Longest text PriMus takes, in bytes.
const MAX_TEXT: usize = 255;

fn write_error(e: PriError) -> ScoresError {
    ScoresError::Write(e.to_string())
}

/// `barlines` (staff ranges whose barlines are drawn through, covering
/// every staff once) with those touching staves `first..=last` merged into
/// one range covering them all.
fn through_barlines(barlines: &[(usize, usize)], first: usize, last: usize) -> Vec<(usize, usize)> {
    let touches = |&&(a, b): &&(usize, usize)| a <= last && first <= b;
    let (lo, hi) = barlines
        .iter()
        .filter(touches)
        .fold((first, last), |(lo, hi), &(a, b)| (lo.min(a), hi.max(b)));
    let mut out: Vec<(usize, usize)> = barlines.iter().filter(|r| !touches(r)).copied().collect();
    out.push((lo, hi));
    out.sort_unstable();
    out
}

/// Writes `score` as a `.pri` file, noting in `losses` what PriMus can't
/// take or gets only approximately: repeat counts other than 2, minor
/// modes, barline styles, marks without a PriMus symbol, durations and
/// notes it can't write, and grace notes it has no place for.
pub fn write(score: &Score, losses: &mut LossReport) -> Result<Vec<u8>> {
    if score.parts.is_empty() {
        return Err(ScoresError::Unsupported(
            "cannot write an empty score to PriMus format".into(),
        ));
    }
    // Barline styles and composite meters are reported where they're
    // written; note values PriMus lacks are quantized (and reported) there.
    report_unwritten(
        score,
        |feature| match feature {
            Feature::Clef(clef) => clef_writable(clef),
            Feature::TimeSymbol(symbol) => symbol != TimeSymbol::SingleNumber,
            Feature::NoteValue(value) => matches!(value, NoteValue::Long | NoteValue::Breve),
            Feature::CompositeMeter { .. }
            | Feature::Barline(_)
            | Feature::GraceSlash
            | Feature::Cue
            | Feature::SlurStyle
            | Feature::ClefChange => true,
            Feature::ChurchMode(_) => false,
            Feature::Lyric
            | Feature::Credit(_)
            | Feature::ShortName
            | Feature::Direction
            | Feature::RehearsalMark => true,
            Feature::Technical(_)
            | Feature::Arpeggio
            | Feature::Spanner(_)
            | Feature::TremoloPair => true,
            Feature::Tuning | Feature::TabPosition => true,
            Feature::Piece => false,
        },
        losses,
    );
    // A multi-staff part is written as consecutive staves joined by a
    // brace; PriMus has no cross-staff notes.
    let mut braces = Vec::new();
    let mut first_staff = 0;
    for part in &score.parts {
        let staves = usize::from(part.staff_count());
        if staves > 1 {
            braces.push((first_staff, first_staff + staves - 1));
        }
        first_staff += staves;
    }
    let cross_staff = score
        .parts
        .iter()
        .flat_map(|p| &p.measures)
        .flat_map(|m| &m.voices)
        .flat_map(|v| &v.events)
        .flat_map(Event::notes)
        .filter(|n| n.staff.is_some())
        .count();
    losses.note_n("cross-staff notes", cross_staff);
    let split = score.with_single_staff_parts();
    let score: &Score = &split;
    let mut file = PriFile::from_bytes(TEMPLATE).map_err(write_error)?;
    let doc = &mut file.document;
    let measure_count = score
        .parts
        .iter()
        .map(|p| p.measures.len())
        .max()
        .unwrap_or(0)
        .max(1);

    // The template's staff plays a choir "ooh"; start from a piano sound,
    // which every added staff copies.
    if let Some(mut midi) = doc.instrument_midi(0) {
        midi.program = 0;
        doc.set_instrument_midi(0, midi);
    }
    for p in 1..score.parts.len() {
        doc.add_staff(p - 1).map_err(write_error)?;
    }
    if !braces.is_empty() {
        let mut groups = doc.piece_staff_groups(0).unwrap_or_default();
        groups.braces = braces.clone();
        for &(a, b) in &braces {
            groups.barlines = through_barlines(&groups.barlines, a, b);
        }
        doc.set_staff_groups(&groups).map_err(write_error)?;
    }
    let mut part_slots = Vec::new();
    for (p, part) in score.parts.iter().enumerate() {
        let clef = part
            .measures
            .iter()
            .find_map(|m| m.attributes.clef)
            .unwrap_or_default();
        // PriMus tunes only tablature staves, lowest string first.
        let tuning: Vec<u8> = part
            .tuning
            .iter()
            .rev()
            .filter_map(|p| u8::try_from(p.to_midi_number()).ok())
            .collect();
        let tablature = clef == Clef::Tab
            && !tuning.is_empty()
            && tuning.len() == part.tuning.len()
            && doc.set_instrument_tablature(p, &tuning);
        if !tablature && !part.tuning.is_empty() {
            losses.note("string tunings of staves not written as tablature");
        }
        if part.capo > 0 {
            losses.note("capos");
        }
        if clef == Clef::Percussion {
            doc.set_instrument_percussion(p);
        } else {
            if !tablature {
                doc.set_instrument_clef(p, clef_to_primus(clef));
            }
            if let (Some(program), Some(mut midi)) =
                (part.instrument.midi_program, doc.instrument_midi(p))
            {
                midi.program = program.min(127);
                doc.set_instrument_midi(p, midi);
            }
        }
        let transposition = part.instrument.transposition;
        if !transposition.is_none() {
            doc.set_instrument_transposition(
                p,
                PriTransposition {
                    steps: transposition.diatonic,
                    // PriMus gets the semitones from these fifths modulo
                    // 12, so any whole number of twelve fifths can go.
                    fifths: ((transposition.fifths() + 5).rem_euclid(12) - 5) as i8,
                },
            );
        }
        if let Some(mut names) = doc.instrument_names(p)
            && (part.name.is_some() || part.short_name.is_some())
        {
            if let Some(name) = &part.name {
                names.long = text(name, losses);
            }
            if let Some(short) = &part.short_name {
                names.short = text(short, losses);
            }
            doc.set_instrument_names(p, &names);
        }
        let numbers: BTreeSet<u8> = part
            .measures
            .iter()
            .flat_map(|m| m.voices.iter().map(|v| v.number))
            .collect();
        let slots: Vec<Option<u8>> = if numbers.is_empty() {
            vec![None]
        } else {
            numbers.into_iter().map(Some).collect()
        };
        for _ in 1..slots.len() {
            doc.add_voice(p).map_err(write_error)?;
        }
        part_slots.push(slots);
    }

    let specs = measure_specs(score, measure_count, losses);
    doc.set_measures(&specs, MEASURES_PER_SYSTEM)
        .map_err(write_error)?;

    // The segno goes on the first note of its measure where there is one.
    let segnos: Vec<bool> = (0..measure_count)
        .map(|m| {
            shared_measure(score, m).is_some_and(|s| s.navigation.contains(&Navigation::Segno))
        })
        .collect();
    let mut segno_placed = vec![false; measure_count];

    // Free texts: score-wide ones above the top staff, the rest with
    // their staff.
    let mut measure_texts: Vec<MeasureText> = Vec::new();
    for (p, part) in score.parts.iter().enumerate() {
        for (m, measure) in part.measures.iter().enumerate().take(measure_count) {
            for d in measure.directions.iter().filter(|d| d.position <= 0.0) {
                measure_texts.push(measure_text(m, p, d, losses));
            }
        }
    }

    // Every voice's elements, then the measures' lengths from all of them.
    let mut voices: Vec<(usize, Vec<BuiltMeasure>)> = Vec::new();
    // Voices whose stems all point one way.
    let mut stem_settings: Vec<(usize, VoiceStems)> = Vec::new();
    for (p, part) in score.parts.iter().enumerate() {
        let staff_voices: Vec<usize> = (0..doc.voice_count())
            .filter(|&v| doc.voice_instrument(v) == Some(p))
            .collect();
        let percussion = part
            .measures
            .iter()
            .find_map(|m| m.attributes.clef)
            .is_some_and(|c| c == Clef::Percussion);
        let strings = doc
            .instrument_strings(p)
            .map_or(0, |s| u8::try_from(s.len()).unwrap_or(0));
        for (k, &number) in part_slots[p].iter().enumerate() {
            let Some(&v) = staff_voices.get(k) else {
                return Err(ScoresError::Write(format!(
                    "part {}: voice {k} was not created",
                    p + 1
                )));
            };
            // Texts partway through a measure go on the first voice's note
            // there; those at its start are measure texts.
            let mut built: Vec<BuiltMeasure> = (0..measure_count)
                .map(|m| {
                    let texts: Vec<&Direction> = part
                        .measures
                        .get(m)
                        .filter(|_| k == 0)
                        .map(|m| m.directions.iter().filter(|d| d.position > 0.0).collect())
                        .unwrap_or_default();
                    let staff = Staff {
                        percussion,
                        strings,
                    };
                    build_measure(voice_events(part, m, number), &texts, staff, losses)
                })
                .collect();
            for (m, b) in built.iter_mut().enumerate() {
                for d in b.unplaced.drain(..) {
                    measure_texts.push(measure_text(m, p, &d, losses));
                }
            }
            if p == 0 && k == 0 {
                for (m, b) in built.iter_mut().enumerate() {
                    if segnos[m] && b.add_segno() {
                        segno_placed[m] = true;
                    }
                }
            }
            if let Some(stems) = voice_stems(part, number, losses) {
                stem_settings.push((v, stems));
            }
            voices.push((v, built));
        }
    }
    // PriMus keeps a measure's actual length apart from its time signature
    // (pickups, shortened measures at a hymn's phrase ends, a scale written
    // out in one long measure): each measure is as long as its longest
    // voice, an empty one as its time signature.
    let lengths: Vec<u32> = (0..measure_count)
        .map(|m| {
            voices
                .iter()
                .map(|(_, built)| built[m].ticks())
                .max()
                .filter(|&t| t > 0)
                .unwrap_or_else(|| specs[m].time.ticks().unwrap_or(3840))
        })
        .collect();

    let mut written = BTreeSet::new();
    for (v, built) in voices {
        let (measures, marks) = fit_voice(built, &lengths)?;
        let mut spans = wedge_spans(&marks, &measures);
        spans.extend(slur_spans(&marks, &measures));
        spans.extend(line_spans(&marks, &measures, losses));
        if doc.write_voice_with_spans(v, &measures, &spans).is_err() {
            doc.write_voice(v, &measures).map_err(write_error)?;
        }
        written.insert(v);
    }
    for (v, stems) in stem_settings {
        doc.set_voice_stems(v, stems);
    }
    for v in (0..doc.voice_count()).filter(|v| !written.contains(v)) {
        let empty: Vec<PriMeasure> = lengths
            .iter()
            .map(|&ticks| PriMeasure {
                ticks,
                elements: Vec::new(),
            })
            .collect();
        doc.write_voice(v, &empty).map_err(write_error)?;
    }

    for (p, part) in score.parts.iter().enumerate() {
        let mut current = part.measures.iter().find_map(|m| m.attributes.clef);
        let mut changes = Vec::new();
        for (m, measure) in part.measures.iter().enumerate() {
            let at_start = measure.attributes.clef.filter(|_| m > 0).map(|c| (0.0, c));
            let within = measure.clef_changes.iter().map(|c| (c.position, c.clef));
            for (position, clef) in at_start.into_iter().chain(within) {
                if Some(clef) == current {
                    continue;
                }
                changes.push(ClefChange {
                    measure: m as u32,
                    tick: (position * f64::from(TICKS_PER_QUARTER)).round() as u32,
                    clef: clef_to_primus(clef),
                });
                current = Some(clef);
            }
        }
        if !changes.is_empty() {
            doc.set_instrument_clef_changes(p, &changes);
        }
    }

    let title = score.title.as_deref().map(|t| text(t, losses));
    doc.set_title(title.clone().unwrap_or_default());
    let credits = &score.credits;
    // PriMus has one slot for the lyricist or the arranger.
    if credits.lyricist.is_some() && credits.arranger.is_some() {
        losses.note("arrangers");
    }
    let mut credit = |t: &Option<String>| t.as_deref().map(|t| text(t, losses));
    let header = HeaderTexts {
        title,
        subtitle: credit(&credits.subtitle),
        composer: credit(&score.composer),
        lyricist: credit(&credits.lyricist).or_else(|| credit(&credits.arranger)),
        copyright: credit(&credits.copyright),
    };
    doc.set_header_texts(&header).map_err(write_error)?;

    let mut marks = Vec::new();
    let mut current_bpm = None;
    for m in 0..measure_count {
        let Some(tempo) = score
            .parts
            .iter()
            .find_map(|p| p.measures.get(m).and_then(|m| m.attributes.tempo))
        else {
            continue;
        };
        if m == 0
            && let Some(t) = PriTempo::from_bpm(f64::from(tempo.bpm))
        {
            doc.set_tempo(t).map_err(write_error)?;
        }
        let bpm = tempo.bpm.round() as u32;
        if bpm > 0 && current_bpm != Some(bpm) {
            marks.push(TempoMark::new(m, 4, false, bpm));
            current_bpm = Some(bpm);
        }
    }
    if !marks.is_empty() {
        doc.set_tempo_marks(&marks).map_err(write_error)?;
    }

    let endings: Vec<RepeatEnding> = (0..measure_count)
        .filter_map(|m| {
            let ending = shared_measure(score, m)?.barline.ending.as_ref()?;
            let last = (m + ending.measures.max(1) as usize - 1).min(measure_count - 1);
            Some(RepeatEnding {
                first: u16::try_from(m).ok()?,
                last: u16::try_from(last).ok()?,
                text: ending_label(&ending.numbers),
                open: !ending.closed,
            })
        })
        .collect();
    if !endings.is_empty() {
        doc.set_repeat_endings(&endings).map_err(write_error)?;
    }

    let rehearsal_marks: Vec<RehearsalMark> = (0..measure_count)
        .filter_map(|m| {
            let label = shared_measure(score, m)?.rehearsal_mark.as_deref()?;
            Some(RehearsalMark::new(m, text(label, losses)))
        })
        .collect();
    let mut texts: Vec<MeasureText> = (0..measure_count)
        .flat_map(|m| {
            let navigation = shared_measure(score, m).map_or(&[][..], |s| &s.navigation[..]);
            navigation
                .iter()
                .filter(|&&n| !(n == Navigation::Segno && segno_placed[m]))
                .map(move |&n| MeasureText::above(m, navigation_text(n)))
                .collect::<Vec<_>>()
        })
        .collect();
    texts.extend(measure_texts);
    if !texts.is_empty() {
        doc.set_measure_texts(&texts).map_err(write_error)?;
    }
    if !rehearsal_marks.is_empty() {
        doc.set_rehearsal_marks(&rehearsal_marks)
            .map_err(write_error)?;
    }

    file.to_bytes().map_err(write_error)
}

/// A direction as a free text at the start of measure `m`: above the
/// score for the top part's texts above the staff, otherwise with part
/// `p`'s staff.
fn measure_text(m: usize, p: usize, d: &Direction, losses: &mut LossReport) -> MeasureText {
    let t = text(&d.text, losses);
    match (p, d.placement) {
        (0, Placement::Above) => MeasureText::above(m, t),
        (_, Placement::Below) => MeasureText::below(m, p, t),
        (_, Placement::Above) => MeasureText {
            staff: Some(p),
            y: -1100,
            ..MeasureText::below(m, p, t)
        },
    }
}

/// A text as PriMus can store it: Windows-1252, at most 255 bytes.
fn text(s: &str, losses: &mut LossReport) -> String {
    let encodable = windows_1252(s);
    if encodable != s {
        losses.note("texts with characters outside Windows-1252");
    }
    if encodable.chars().count() > MAX_TEXT {
        losses.note("texts longer than 255 characters, shortened");
    }
    encodable.chars().take(MAX_TEXT).collect()
}

/// Measure `m` of the first part that has it: where the barline, repeats,
/// endings and navigation shared by all staves are taken from.
fn shared_measure(score: &Score, m: usize) -> Option<&Measure> {
    score.parts.iter().find_map(|p| p.measures.get(m))
}

fn measure_specs(score: &Score, count: usize, losses: &mut LossReport) -> Vec<MeasureSpec> {
    let mut time = PriTimeSignature::new(4, 4);
    let mut key = 0i8;
    (0..count)
        .map(|m| {
            if let Some(t) = score
                .parts
                .iter()
                .find_map(|p| p.measures.get(m)?.attributes.time_signature)
            {
                let candidate = match (t.symbol, t.composite.map(|c| c.groups().to_vec())) {
                    (TimeSymbol::Common, _) if (t.beats, t.beat_type) == (4, 4) => {
                        PriTimeSignature::common()
                    }
                    (TimeSymbol::Cut, _) if (t.beats, t.beat_type) == (2, 2) => {
                        PriTimeSignature::cut()
                    }
                    (_, Some(groups)) if groups.len() == 2 => PriTimeSignature::composite(
                        groups[0].0,
                        groups[0].1,
                        groups[1].0,
                        groups[1].1,
                    ),
                    (_, Some(_)) => {
                        losses
                            .note("composite meters of more than two parts, written as their sum");
                        PriTimeSignature::new(t.beats, t.beat_type)
                    }
                    _ => PriTimeSignature::new(t.beats, t.beat_type),
                };
                if candidate.ticks().is_some() {
                    time = candidate;
                } else {
                    losses.note("time signatures PriMus can't write");
                }
            }
            // PriMus stores the sounding key; the model's is the written one.
            if let Some((k, part)) = score
                .parts
                .iter()
                .find_map(|p| Some((p.measures.get(m)?.attributes.key_signature?, p)))
            {
                if k.mode == Mode::Minor {
                    losses.note("minor modes");
                }
                key = part.instrument.transposition.sounding_key(k).fifths;
            }
            let barline = shared_measure(score, m).map(|s| &s.barline);
            if barline
                .and_then(|b| b.repeat_end)
                .is_some_and(|times| times != 2)
            {
                losses.note("repeat counts above two");
            }
            let ends = barline.is_some_and(|b| b.repeat_end.is_some());
            let next_starts = shared_measure(score, m + 1).is_some_and(|s| s.barline.repeat_start);
            let closing = match (ends, next_starts) {
                (true, true) => PriBarline::RepeatEndStart,
                (true, false) => PriBarline::RepeatEnd,
                (false, true) => PriBarline::RepeatStart,
                (false, false) => barline.map_or(PriBarline::Normal, |b| {
                    match b.kind {
                        BarlineType::Heavy => losses.note("heavy barlines, written as final"),
                        BarlineType::HeavyHeavy => {
                            losses.note("heavy double barlines, written as double")
                        }
                        BarlineType::Tick | BarlineType::Short => {
                            losses.note("tick and short barlines, written as regular")
                        }
                        _ => {}
                    }
                    barline_kind_to_primus(b.kind)
                }),
            };
            MeasureSpec::new(time, key).with_barline(closing)
        })
        .collect()
}

fn voice_events(part: &Part, m: usize, number: Option<u8>) -> &[Event] {
    let Some(measure) = part.measures.get(m) else {
        return &[];
    };
    match number {
        Some(n) => measure
            .voices
            .iter()
            .find(|v| v.number == n)
            .map_or(&[][..], |v| &v.events),
        None => &[],
    }
}

/// The hairpin and slur marks an element carries, which become spans once
/// the voice's elements are in place.
#[derive(Clone, Debug, Default)]
struct Marks {
    wedge: Option<Wedge>,
    slur: Slur,
    /// How the slur starting here is drawn.
    slur_style: LineStyle,
    /// Lines starting or stopping here (the first note's).
    spanners: Vec<Spanner>,
}

/// A measure's elements before it is fitted to its length, with the marks
/// each element carries.
struct BuiltMeasure {
    elements: Vec<(Element, Marks)>,
    /// Texts with no note at or after their position to go on.
    unplaced: Vec<Direction>,
}

impl BuiltMeasure {
    fn ticks(&self) -> u32 {
        self.elements.iter().filter_map(|(e, _)| e.ticks()).sum()
    }

    /// Puts a segno symbol on the first note or chord; `false` if there is
    /// none.
    fn add_segno(&mut self) -> bool {
        let segno = NoteSymbol::new(kind::SEGNO);
        for (element, _) in &mut self.elements {
            let symbols = match element {
                Element::Note(n) => &mut n.symbols,
                Element::Chord(c) => &mut c.symbols,
                _ => continue,
            };
            if symbols.len() < MAX_SYMBOLS {
                symbols.push(segno);
                return true;
            }
        }
        false
    }
}

fn is_grace(event: &Event) -> bool {
    match event {
        Event::Note(n) => n.grace,
        Event::Chord(notes) => notes.iter().all(|n| n.grace),
        Event::Rest(_) => false,
    }
}

/// What a voice's staff is: a drum staff, or a tablature staff of
/// `strings` strings (`0` for none).
#[derive(Clone, Copy)]
struct Staff {
    percussion: bool,
    strings: u8,
}

/// The stem direction every note of voice `number` of `part` has, if one
/// is set: PriMus fixes stems per voice, so mixed or partly set directions
/// are noted in `losses` and left to PriMus.
fn voice_stems(part: &Part, number: Option<u8>, losses: &mut LossReport) -> Option<VoiceStems> {
    let stems: Vec<Option<Stem>> = part
        .measures
        .iter()
        .flat_map(|m| &m.voices)
        .filter(|v| Some(v.number) == number)
        .flat_map(|v| &v.events)
        .filter_map(|e| e.notes().first())
        .map(|n| n.stem)
        .collect();
    match stems.first().copied().flatten() {
        Some(stem) if stems.iter().all(|&s| s == Some(stem)) => Some(match stem {
            Stem::Up => VoiceStems::Up,
            Stem::Down => VoiceStems::Down,
        }),
        _ => {
            let set = stems.iter().filter(|s| s.is_some()).count();
            losses.note_n("stem directions (PriMus sets them per voice)", set);
            None
        }
    }
}

fn build_measure(
    events: &[Event],
    texts: &[&Direction],
    staff: Staff,
    losses: &mut LossReport,
) -> BuiltMeasure {
    let percussion = staff.percussion;
    let mut elements = Vec::new();
    let mut pending: Vec<&Direction> = texts.to_vec();
    let mut pair_strokes: Option<u8> = None;
    let mut position = 0.0;
    for (i, event) in events.iter().enumerate() {
        if !is_grace(event) {
            position += event.duration().quarter_length();
        }
        if is_grace(event) {
            // A grace note needs a note or chord after it in its measure.
            let followed = events[i + 1..]
                .iter()
                .find(|e| !is_grace(e))
                .is_some_and(|e| !matches!(e, Event::Rest(_)));
            if percussion {
                losses.note("grace notes on percussion staves");
                continue;
            }
            if !followed {
                losses.note("grace notes without a following note");
                continue;
            }
        }
        let pair = pair_strokes.take().or_else(|| tremolo_pair(event));
        if pair.is_some() && tremolo_pair(event).is_some() {
            // The partner, next, alternates with this note.
            pair_strokes = pair;
        }
        if let Some(mut element) = element(event, pair, staff, losses) {
            // Texts up to this note's end go on it.
            let (here, later): (Vec<&Direction>, Vec<&Direction>) = pending
                .iter()
                .partition(|d| d.position < position - 1e-9 && !is_grace(event));
            if !here.is_empty() && matches!(element, Element::Note(_) | Element::Chord(_)) {
                let note_texts: Vec<NoteText> = here
                    .iter()
                    .map(|d| {
                        let t = text(&d.text, losses);
                        match d.placement {
                            Placement::Above => NoteText::above(t),
                            Placement::Below => NoteText::below(t),
                        }
                    })
                    .collect();
                element = match element {
                    Element::Note(n) => Element::Note(n.with_texts(note_texts)),
                    Element::Chord(c) => Element::Chord(c.with_texts(note_texts)),
                    other => other,
                };
                pending = later;
            }
            let notes: &[Note] = match event {
                Event::Note(n) => std::slice::from_ref(n),
                Event::Chord(notes) => notes,
                Event::Rest(_) => &[],
            };
            let rest_wedge = match event {
                Event::Rest(rest) => rest.wedge,
                _ => None,
            };
            let marks = Marks {
                wedge: notes.iter().find_map(|n| n.wedge).or(rest_wedge),
                slur: Slur::from_flags(
                    notes.iter().any(|n| n.slur.starts()),
                    notes.iter().any(|n| n.slur.stops()),
                ),
                slur_style: notes
                    .iter()
                    .find(|n| n.slur.starts())
                    .map_or(LineStyle::Solid, |n| n.slur_style),
                spanners: notes
                    .first()
                    .map(|n| n.spanners.clone())
                    .unwrap_or_default(),
            };
            elements.push((element, marks));
        }
    }
    BuiltMeasure {
        elements,
        unplaced: pending.into_iter().cloned().collect(),
    }
}

/// A duration as a value PriMus writes; one it can't (more dots, an
/// uneven tuplet) as the nearest plain value.
fn value(duration: Duration, losses: &mut LossReport) -> Option<Value> {
    value_from_duration(duration).or_else(|| {
        losses.note(if duration.dots > 2 {
            "notes with more than two dots, quantized"
        } else {
            "tuplets PriMus can't write, quantized"
        });
        value_from_duration(Duration::from_quarter_length_quantized(
            duration.quarter_length(),
        ))
    })
}

/// The strokes of a two-note tremolo starting at `event`.
fn tremolo_pair(event: &Event) -> Option<u8> {
    let note = match event {
        Event::Note(n) => n,
        Event::Chord(notes) => notes.first()?,
        Event::Rest(_) => return None,
    };
    note.ornaments.iter().find_map(|o| match o {
        Ornament::TremoloPair(strokes) => Some(*strokes),
        _ => None,
    })
}

/// `event` as a PriMus element; `pair` the strokes of the two-note
/// tremolo it is part of, which PriMus draws at twice the value.
fn element(
    event: &Event,
    pair: Option<u8>,
    staff: Staff,
    losses: &mut LossReport,
) -> Option<Element> {
    let percussion = staff.percussion;
    let mut duration = event.duration();
    if pair.is_some() {
        match duration.base.longer() {
            Some(longer) => duration.base = longer,
            None => losses.note("two-note tremolos"),
        }
    }
    let value = value(duration, losses)?;
    let chord_symbol = event.chord_symbol().and_then(|c| {
        let symbol = primus_scores::ChordSymbol::parse(&c.to_string());
        if symbol.is_none() {
            losses.note("chord symbols without a PriMus chord type");
        }
        symbol
    });
    let notes: &[Note] = match event {
        Event::Note(n) => std::slice::from_ref(n),
        Event::Chord(notes) => notes,
        Event::Rest(rest) => {
            if rest.cue {
                losses.note("cue rests, written at full size");
            }
            let mut out = PriRest::new(value);
            if rest.fermata {
                out.symbols.push(NoteSymbol::new(kind::FERMATA));
            }
            if let Some(dynamic) = &rest.dynamic {
                match dynamic_kind(dynamic) {
                    Some(k) => out.symbols.push(NoteSymbol::new(k)),
                    None => losses.note("dynamics without a PriMus symbol"),
                }
            }
            out.chord_symbol = chord_symbol;
            return Some(if out.symbols.is_empty() && out.chord_symbol.is_none() {
                Element::Rest(value)
            } else {
                Element::RestWith(out)
            });
        }
    };
    let symbols = symbols(notes, losses);
    let tremolo = notes
        .iter()
        .flat_map(|n| &n.ornaments)
        .find_map(|o| match o {
            Ornament::Tremolo(strokes) => Some(Tremolo::single((*strokes).clamp(1, 5))),
            _ => None,
        })
        .or(pair.map(|strokes| Tremolo::alternating(strokes.clamp(1, 5))));

    if percussion {
        let mut sounds: Vec<u8> = notes
            .iter()
            .filter_map(|n| u8::try_from(n.pitch.to_midi_number()).ok())
            .filter(|&k| k <= 127)
            .collect();
        sounds.sort_unstable();
        sounds.dedup();
        if sounds.is_empty() {
            return Some(Element::Rest(value));
        }
        let mut drums = Drums::new(value, sounds);
        drums.symbols = symbols;
        return Some(Element::Drums(drums));
    }

    // Staff step, alteration, tied on, notehead.
    let mut tones: Vec<(u8, i8, bool, NoteHead)> = Vec::new();
    for n in notes {
        let Some((step, alteration)) =
            staff_step_from_pitch(n.pitch).filter(|&(step, alteration)| {
                PriNote::new(step, alteration, value).midi_pitch().is_some()
            })
        else {
            losses.note("notes out of range");
            continue;
        };
        if tones.iter().any(|t| (t.0, t.1) == (step, alteration)) {
            continue;
        }
        tones.push((
            step,
            alteration,
            matches!(n.tie, Tie::Start | Tie::StartStop),
            notehead_to_primus(n.notehead),
        ));
    }
    if tones.is_empty() {
        return Some(Element::Rest(value));
    }
    if is_grace(event) {
        let pairs: Vec<(u8, i8)> = tones.iter().map(|t| (t.0, t.1)).collect();
        let grace = Grace::chord(value, &pairs);
        return Some(Element::Grace(if notes[0].grace_slash {
            grace.slashed()
        } else {
            grace
        }));
    }
    let display = primus_scores::notes::NoteDisplay {
        cue: notes[0].cue,
        beam: notes[0].beam.and_then(|b| match b {
            Beam::Begin => Some(BeamMark::Start),
            Beam::End => Some(BeamMark::End),
            Beam::Unbeamed => Some(BeamMark::Unbeamed),
            Beam::Continue => None,
        }),
        arpeggio: notes[0].arpeggio.map(|a| match a {
            Arpeggio::Plain => primus_scores::notes::Arpeggio::Plain,
            Arpeggio::Up => primus_scores::notes::Arpeggio::Up,
            Arpeggio::Down => primus_scores::notes::Arpeggio::Down,
        }),
        ..Default::default()
    };
    let glissando = notes[0].spanners.iter().find_map(|s| match s.kind {
        SpannerKind::Glissando { wavy } if s.edge == SpanEdge::Start => Some(wavy),
        _ => None,
    });
    let lyrics = lyric_lines(&notes[0].lyrics, losses);
    // Where each tone is played on a tablature staff (PriMus numbers the
    // strings from the lowest, `0`).
    let tab_of = |step: u8, alteration: i8| {
        let note = notes
            .iter()
            .find(|n| staff_step_from_pitch(n.pitch) == Some((step, alteration)))?;
        let tab = note.tab?;
        let string = staff.strings.checked_sub(tab.string)?;
        Some(primus_scores::notes::TabPosition {
            string,
            fret: tab.fret,
        })
    };
    let tabbed = notes.iter().filter(|n| n.tab.is_some()).count();
    if tabbed > 0 && staff.strings == 0 {
        losses.note_n(
            "tablature strings and frets on staves not written as tablature",
            tabbed,
        );
    }
    let element = if let [(step, alteration, tied, notehead)] = tones[..] {
        let mut note = PriNote::new(step, alteration, value)
            .with_lyrics(lyrics)
            .with_symbols(symbols)
            .with_notehead(notehead)
            .with_display(display);
        note.tie_to_next = tied;
        note.tab = tab_of(step, alteration);
        note.chord_symbol = chord_symbol;
        note.tremolo = tremolo;
        if let Some(wavy) = glissando {
            let line = if wavy {
                LineShape::Wave
            } else {
                LineShape::Straight { dashes: 0 }
            };
            note = note.with_glissando(primus_scores::notes::NoteGraphic::glissando(line));
        }
        Element::Note(note)
    } else {
        let pairs: Vec<(u8, i8)> = tones.iter().map(|t| (t.0, t.1)).collect();
        let mut chord = Chord::new(value, &pairs)
            .with_lyrics(lyrics)
            .with_symbols(symbols)
            .with_display(display);
        for tone in &mut chord.tones {
            if let Some(t) = tones
                .iter()
                .find(|t| (t.0, t.1) == (tone.staff_step, tone.alteration))
            {
                tone.tie_to_next = t.2;
                tone.notehead = t.3;
                tone.tab = tab_of(t.0, t.1);
            }
        }
        chord.chord_symbol = chord_symbol;
        chord.tremolo = tremolo;
        if glissando.is_some() {
            losses.note("glissandos from chords");
        }
        Element::Chord(chord)
    };
    Some(element)
}

/// A note's syllables as PriMus lyric lines, one per verse up to the last
/// (an empty line for a verse it has none in).
fn lyric_lines(lyrics: &[Lyric], losses: &mut LossReport) -> Vec<LyricLine> {
    let verses = lyrics.iter().map(|l| l.verse).max().unwrap_or(0);
    (1..=verses)
        .map(|verse| match lyrics.iter().find(|l| l.verse == verse) {
            Some(l) => LyricLine {
                text: text(&l.text, losses),
                connector: if l.syllabic.continues() {
                    LyricConnector::Hyphen
                } else if l.extend {
                    LyricConnector::Extender
                } else {
                    LyricConnector::None
                },
                label: l.label.clone(),
            },
            None => LyricLine::new(""),
        })
        .collect()
}

/// A note's (or chord's) symbols, dynamic first (PriMus drops an
/// articulation listed before a dynamic).
fn symbols(notes: &[Note], losses: &mut LossReport) -> Vec<NoteSymbol> {
    let mut kinds: Vec<u8> = Vec::new();
    if let Some(dynamic) = notes.iter().find_map(|n| n.dynamic.as_ref()) {
        match dynamic_kind(dynamic) {
            Some(k) => kinds.push(k),
            None => losses.note("dynamics without a PriMus symbol"),
        }
    }
    for n in notes {
        for articulation in &n.articulations {
            let written = articulation_kinds(articulation);
            if written.is_empty() {
                losses.note("articulations without a PriMus symbol");
            }
            kinds.extend(written);
        }
        for ornament in &n.ornaments {
            match ornament_kind(ornament) {
                Some(k) => {
                    if *ornament == Ornament::Shake {
                        losses.note("shakes, written as short trills");
                    }
                    kinds.push(k);
                }
                // Written as a tremolo, not a symbol.
                None if matches!(ornament, Ornament::Tremolo(_) | Ornament::TremoloPair(_)) => {}
                None => losses.note("ornaments without a PriMus symbol"),
            }
        }
    }
    for t in notes.iter().flat_map(|n| &n.technical) {
        match technical_kind(t) {
            Some(k) => kinds.push(k),
            None => losses.note("technical marks without a PriMus symbol"),
        }
    }
    for spanner in notes.iter().flat_map(|n| &n.spanners) {
        if spanner.kind == (SpannerKind::Pedal { line: false }) {
            kinds.push(match spanner.edge {
                SpanEdge::Start => kind::PEDAL,
                SpanEdge::Stop => kind::PEDAL_RELEASE,
            });
        }
    }
    if notes.iter().any(|n| n.fermata) {
        kinds.push(kind::FERMATA);
    }
    let mut seen = BTreeSet::new();
    kinds.retain(|k| seen.insert(*k));
    losses.note_n(
        "marks beyond the eight a note can hold",
        kinds.len().saturating_sub(MAX_SYMBOLS),
    );
    kinds.truncate(MAX_SYMBOLS);
    kinds.into_iter().map(NoteSymbol::new).collect()
}

/// Each element's marks, for one measure.
type MeasureMarks = Vec<Marks>;

/// A voice's measures fitted to `lengths` — gaps filled with rests, all-rest measures left empty (PriMus draws a
/// whole-measure rest) — and ties that don't reach a same-pitch next note
/// removed. Also each element's marks.
fn fit_voice(
    built: Vec<BuiltMeasure>,
    lengths: &[u32],
) -> Result<(Vec<PriMeasure>, Vec<MeasureMarks>)> {
    let mut measures = Vec::new();
    let mut all_marks = Vec::new();
    for (m, (b, &length)) in built.into_iter().zip(lengths).enumerate() {
        let ticks = b.ticks();
        let (mut elements, mut marks): (Vec<_>, Vec<_>) = b.elements.into_iter().unzip();
        let rests = rests_filling(length - ticks).ok_or_else(|| {
            ScoresError::Write(format!(
                "measure {}: its notes can't be padded to the measure's length",
                m + 1
            ))
        })?;
        marks.extend(rests.iter().map(|_| Marks::default()));
        elements.extend(rests.into_iter().map(Element::Rest));
        if elements.iter().all(|e| matches!(e, Element::Rest(_))) {
            elements.clear();
            marks.clear();
        }
        measures.push(PriMeasure {
            ticks: length,
            elements,
        });
        all_marks.push(marks);
    }
    clear_dangling_ties(&mut measures);
    Ok((measures, all_marks))
}

/// The pitches an element sounds, for matching ties.
fn tone_pitches(element: &Element) -> Vec<u8> {
    match element {
        Element::Note(n) => n.midi_pitch().into_iter().collect(),
        Element::Chord(c) => c.tones.iter().filter_map(|t| t.midi_pitch()).collect(),
        _ => Vec::new(),
    }
}

fn clear_dangling_ties(measures: &mut [PriMeasure]) {
    let positions: Vec<(usize, usize)> = measures
        .iter()
        .enumerate()
        .flat_map(|(m, measure)| (0..measure.elements.len()).map(move |e| (m, e)))
        .collect();
    for (i, &(m, e)) in positions.iter().enumerate() {
        let next = positions
            .get(i + 1)
            .map(|&(nm, ne)| tone_pitches(&measures[nm].elements[ne]))
            .unwrap_or_default();
        match &mut measures[m].elements[e] {
            Element::Note(n) => {
                if n.tie_to_next && !n.midi_pitch().is_some_and(|p| next.contains(&p)) {
                    n.tie_to_next = false;
                }
            }
            Element::Chord(c) => {
                for tone in &mut c.tones {
                    if tone.tie_to_next && !tone.midi_pitch().is_some_and(|p| next.contains(&p)) {
                        tone.tie_to_next = false;
                    }
                }
            }
            _ => {}
        }
    }
}

/// Hairpins from their start and stop marks: each runs to the next stop,
/// or up to the next hairpin's start, or to the voice's last note.
fn wedge_spans(marks: &[MeasureMarks], measures: &[PriMeasure]) -> Vec<Span> {
    let notes: Vec<(ElementRef, Option<Wedge>)> = measures
        .iter()
        .enumerate()
        .flat_map(|(m, measure)| {
            measure
                .elements
                .iter()
                .enumerate()
                .filter(|(_, e)| matches!(e, Element::Note(_) | Element::Chord(_)))
                .map(move |(e, _)| (ElementRef::new(m, e), marks[m].get(e).and_then(|k| k.wedge)))
        })
        .collect();
    let mut spans = Vec::new();
    let mut open: Option<(ElementRef, Wedge)> = None;
    let close = |start: ElementRef, kind: Wedge, end: ElementRef| match kind {
        Wedge::CrescendoStart => Span::crescendo(start, end),
        _ => Span::decrescendo(start, end),
    };
    for (i, &(at, wedge)) in notes.iter().enumerate() {
        match wedge {
            Some(Wedge::Stop) => {
                if let Some((start, kind)) = open.take() {
                    spans.push(close(start, kind, at));
                }
            }
            Some(kind) => {
                if let Some((start, prev)) = open.take() {
                    let end = if i > 0 { notes[i - 1].0 } else { start };
                    spans.push(close(start, prev, end));
                }
                open = Some((at, kind));
            }
            None => {}
        }
    }
    if let (Some((start, kind)), Some(&(end, _))) = (open, notes.last()) {
        spans.push(close(start, kind, end));
    }
    spans
}

/// Ottavas, pedal brackets and other lines from their start and stop
/// marks: each runs from a start to the next stop of its kind. One never
/// stopped is noted as lost.
fn line_spans(
    marks: &[MeasureMarks],
    measures: &[PriMeasure],
    losses: &mut LossReport,
) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut open: Vec<(ElementRef, SpannerKind)> = Vec::new();
    for (m, measure) in measures.iter().enumerate() {
        for (e, element) in measure.elements.iter().enumerate() {
            if !matches!(
                element,
                Element::Note(_) | Element::Chord(_) | Element::Grace(_)
            ) {
                continue;
            }
            let at = ElementRef::new(m, e);
            let Some(k) = marks[m].get(e) else {
                continue;
            };
            // Stops first: a pedal change stops and starts on one note.
            for spanner in k.spanners.iter().filter(|s| s.edge == SpanEdge::Stop) {
                if let Some(i) = open
                    .iter()
                    .position(|(_, kind)| kind.pairs_with(&spanner.kind))
                {
                    let (start, kind) = open.remove(i);
                    if let Some(span) = line_span(start, at, &kind, losses) {
                        spans.push(span);
                    }
                }
            }
            for spanner in k.spanners.iter().filter(|s| s.edge == SpanEdge::Start) {
                open.push((at, spanner.kind.clone()));
            }
        }
    }
    // Glissandos and pedal signs are written without spans.
    for (_, kind) in open {
        if !matches!(
            kind,
            SpannerKind::Glissando { .. } | SpannerKind::Pedal { line: false }
        ) {
            losses.note(Feature::Spanner(SpannerType::of(&kind)).loss_name());
        }
    }
    spans
}

fn line_span(
    start: ElementRef,
    end: ElementRef,
    kind: &SpannerKind,
    losses: &mut LossReport,
) -> Option<Span> {
    Some(match kind {
        SpannerKind::Ottava(octaves @ (-2..=-1 | 1..=2)) => Span::ottava(start, end, *octaves),
        SpannerKind::Ottava(_) => {
            losses.note("ottavas of more than two octaves");
            return None;
        }
        SpannerKind::Pedal { line: true } => Span::pedal(start, end),
        SpannerKind::Line { style, text } => {
            if text.is_some() {
                losses.note("texts at the start of lines");
            }
            let line = match style {
                LineStyle::Solid => SlurLine::Solid,
                LineStyle::Dotted => SlurLine::Dotted,
                LineStyle::Dashed => SlurLine::Dashed,
            };
            Span::horizontal_line(start, end, line, true)
        }
        // Pedal signs are symbols, glissandos note graphics.
        SpannerKind::Pedal { line: false } | SpannerKind::Glissando { .. } => return None,
    })
}

/// Slurs from their start and stop marks, on notes, chords and grace
/// notes: each runs from a start to the next stop. One without a stop, or
/// one that would start and end on the same note, is dropped.
fn slur_spans(marks: &[MeasureMarks], measures: &[PriMeasure]) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut open: Option<(ElementRef, LineStyle)> = None;
    for (m, measure) in measures.iter().enumerate() {
        for (e, element) in measure.elements.iter().enumerate() {
            if !matches!(
                element,
                Element::Note(_) | Element::Chord(_) | Element::Grace(_)
            ) {
                continue;
            }
            let (slur, style) = marks[m]
                .get(e)
                .map_or((Slur::None, LineStyle::Solid), |k| (k.slur, k.slur_style));
            let at = ElementRef::new(m, e);
            if slur.stops()
                && let Some((start, style)) = open.take()
                && start != at
            {
                let span = Span::slur(start, at);
                spans.push(match style {
                    LineStyle::Solid => span,
                    LineStyle::Dotted => span.dotted(),
                    LineStyle::Dashed => span.dashed(),
                });
            }
            if slur.starts() {
                open = Some((at, style));
            }
        }
    }
    spans
}
