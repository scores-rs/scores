//! [`Score`] to the MEI document model.

use crate::convert::{
    OrnamentElement, alter_to_accid_ges, articulation_to_code, barline_type_to_rend, clef_dis,
    clef_to_shape_line, dynamic_to_text, mode_to_attr, navigation_at_measure_end,
    navigation_to_repeat_mark, note_value_to_dur, ornament_to_element, step_to_pname,
    technical_to_code, tie_to_attr, wedge_to_form,
};
use mei_scores::Mei;
use mei_scores::att;
use mei_scores::cmn::{self, Hairpin, MeasureElement, RepeatMark};
use mei_scores::data::{self, BarRendition, Grace, KeySig, OrnamentForm, Place};
use mei_scores::harmony::Harm;
use mei_scores::header::{MeiHead, TitleStmt};
use mei_scores::ornaments::{Mordent, Trill, Turn};
use mei_scores::shared::{
    self, Artic, Chord, ChordElement, ControlElement, Dir, Dynam, KeySigElement, Layer,
    LayerElement, Mdiv, MeterSig, NoteElement, Ornam, ScoreDef, Section, SectionElement, Staff,
    StaffDef, StaffElement, StaffGrp, StaffGrpElement,
};
use scores_core::{
    Barline, BarlineType, Beam, ChordSymbol, Clef, ClefChange, Ending, Event, KeySignature,
    LossReport, Measure, Navigation, Note, Notehead, Part, Placement, Rest, Result, Score,
    ScoresError, TimeSignature,
};
use scores_core::{Feature, TechnicalKind, report_unwritten};

pub fn write(score: &Score, losses: &mut LossReport) -> Result<Vec<u8>> {
    let mut mei = Mei::new();
    if score.title.is_some() || score.composer.is_some() {
        let mut head = MeiHead::default();
        head.file_desc.title_stmt = TitleStmt {
            title: score.title.clone(),
            composer: score.composer.clone(),
        };
        mei.head = Some(head);
    }
    // Each piece is an `<mdiv>` of its own; `<mdiv>` has no title.
    for (index, piece) in std::iter::once(score).chain(&score.pieces).enumerate() {
        if index > 0 {
            if piece.title.is_some() {
                losses.note("titles of further pieces");
            }
            if piece.composer.is_some() && piece.composer != score.composer {
                losses.note("composers of further pieces");
            }
            if !piece.pieces.is_empty() {
                losses.note_n("further pieces", piece.pieces.len());
            }
        }
        report_unwritten(piece, can_write, losses);
        mei.music.body.mdivs.push(mdiv(piece, losses));
    }
    mei.to_bytes()
        .map_err(|e| ScoresError::Write(e.to_string()))
}

/// What `mei_scores` can carry. Slurs aren't written at all (reported
/// with the rest), so their style doesn't matter.
fn can_write(feature: Feature) -> bool {
    match feature {
        Feature::Clef(clef) => clef != Clef::Blank,
        Feature::ChurchMode(_) | Feature::NoteValue(_) | Feature::Barline(_) => true,
        Feature::SlurStyle | Feature::ClefChange | Feature::GraceSlash => true,
        Feature::Direction | Feature::TremoloPair | Feature::Piece => true,
        Feature::Technical(kind) => matches!(
            kind,
            TechnicalKind::Bowing | TechnicalKind::Harmonic | TechnicalKind::OpenOrStopped
        ),
        Feature::TimeSymbol(_) | Feature::CompositeMeter { .. } | Feature::Cue => false,
        Feature::Lyric | Feature::Credit(_) | Feature::ShortName | Feature::RehearsalMark => false,
        Feature::Arpeggio | Feature::Spanner(_) => false,
        Feature::Tuning | Feature::TabPosition => false,
    }
}

fn mdiv(score: &Score, losses: &mut LossReport) -> Mdiv {
    let mut next_n = 1;
    let staff_defs = score
        .parts
        .iter()
        .map(|part| {
            let first_n = next_n;
            next_n += u32::from(part.staff_count());
            staff_grp_element(first_n, part, losses)
        })
        .collect();
    Mdiv {
        score: Some(shared::Score {
            score_def: Some(ScoreDef {
                staff_grp: StaffGrp {
                    content: staff_defs,
                },
            }),
            sections: vec![section(score, losses)],
        }),
        mdivs: Vec::new(),
    }
}

/// A single-staff part's `<staffDef>`, or a multi-staff part's nested
/// `<staffGrp>` of them, each labeled with the part's name (which is how
/// the reader tells it from a group of parts).
fn staff_grp_element(first_n: u32, part: &Part, losses: &mut LossReport) -> StaffGrpElement {
    if part.instrument.midi_program.is_some() {
        losses.note("MIDI programs");
    }
    if !part.is_multi_staff() {
        return StaffGrpElement::StaffDef(staff_def(first_n, 0, part));
    }
    StaffGrpElement::StaffGrp(StaffGrp {
        content: (0..part.staff_count())
            .map(|staff| {
                StaffGrpElement::StaffDef(staff_def(first_n + u32::from(staff), staff, part))
            })
            .collect(),
    })
}

fn staff_def(n: u32, staff: u8, part: &Part) -> StaffDef {
    let attrs = part
        .measures
        .first()
        .map(|m| m.attributes.clone())
        .unwrap_or_default();

    let mut def = StaffDef {
        n: Some(n),
        lines: Some(5),
        label: part.name.clone(),
        ..StaffDef::default()
    };
    if let Some(clef) = attrs.clef_of(staff) {
        let (shape, line) = clef_to_shape_line(clef);
        def.clef_shape = Some(shape);
        def.clef_line = Some(line);
        if let Some((dis, place)) = clef_dis(clef) {
            def.clef_dis = Some(dis);
            def.clef_dis_place = Some(place);
        }
    }
    if let Some(key) = attrs.key_signature {
        def.key_sig = Some(KeySig { fifths: key.fifths });
        def.key_mode = Some(mode_to_attr(key.mode));
    }
    if let Some(ts) = attrs.time_signature {
        def.meter_count = Some(ts.beats);
        def.meter_unit = Some(ts.beat_type);
    }
    let transposition = part.instrument.transposition;
    if !transposition.is_none() {
        def.trans_diat = Some(transposition.diatonic);
        def.trans_semi = Some(transposition.chromatic);
    }
    def
}

fn section(score: &Score, losses: &mut LossReport) -> Section {
    let measure_count = score
        .parts
        .iter()
        .map(|p| p.measures.len())
        .max()
        .unwrap_or(0);
    let mut content = Vec::new();
    let mut track = Track {
        beats: TimeSignature::default().beats,
        times: vec![TimeSignature::default(); score.parts.len()],
    };
    let mut measure_index = 0;
    while measure_index < measure_count {
        let Some(ending) =
            shared_measure(score, measure_index).and_then(|m| m.barline.ending.clone())
        else {
            content.push(SectionElement::Measure(measure(
                score,
                measure_index,
                &mut track,
                losses,
            )));
            measure_index += 1;
            continue;
        };
        let last = ending_span_end(score, measure_index, measure_count, &ending);
        let numbers = ending
            .numbers
            .iter()
            .map(u8::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let lendsym = if ending.closed { "angledown" } else { "none" };
        content.push(SectionElement::Ending(shared::Ending {
            n: Some(numbers),
            lendsym: Some(lendsym.to_string()),
            r#type: None,
            content: (measure_index..=last)
                .map(|index| SectionElement::Measure(measure(score, index, &mut track, losses)))
                .collect(),
        }));
        measure_index = last + 1;
    }
    Section { content }
}

/// A real MEI `<ending>` wraps every measure under its bracket: the last
/// index of the one starting at `start`, clamped to the score and cut short
/// before a measure where another ending starts (`<ending>`s can't nest).
fn ending_span_end(score: &Score, start: usize, measure_count: usize, ending: &Ending) -> usize {
    let nominal = (start + ending.measures.max(1) as usize).min(measure_count);
    (start + 1..nominal)
        .find(|&index| shared_measure(score, index).is_some_and(|m| m.barline.ending.is_some()))
        .map_or(nominal - 1, |next| next - 1)
}

/// Repeats/endings/navigation are measure-level in our model but shared
/// across a whole system in real MEI notation - like MusicXML's plugin, the
/// first part with a measure at this index wins.
fn shared_measure(score: &Score, measure_index: usize) -> Option<&Measure> {
    score
        .parts
        .iter()
        .find_map(|p| p.measures.get(measure_index))
}

/// The meters in effect, for `@tstamp`s.
struct Track {
    /// The first part's beats, for end-of-measure navigation marks.
    beats: u8,
    /// Each part's meter, for its directions.
    times: Vec<TimeSignature>,
}

fn measure(
    score: &Score,
    measure_index: usize,
    track: &mut Track,
    losses: &mut LossReport,
) -> cmn::Measure {
    let shared = shared_measure(score, measure_index);
    let number = shared
        .map(|m| m.number)
        .unwrap_or((measure_index + 1) as u32);
    let barline = shared.map(|m| m.barline.clone()).unwrap_or_default();
    let navigation = shared.map(|m| m.navigation.as_slice()).unwrap_or_default();
    if let Some(ts) = shared.and_then(|m| m.attributes.time_signature) {
        track.beats = ts.beats;
    }

    let mut out = cmn::Measure {
        n: Some(number),
        left: barline.repeat_start.then_some(BarRendition::RptStart),
        ..cmn::Measure::default()
    };
    if let Some(times) = barline.repeat_end {
        out.right = Some(BarRendition::RptEnd);
        out.repeat_count = (times != 2).then_some(times);
        // `rptend` implies its own light-heavy look.
        if !matches!(barline.kind, BarlineType::Regular | BarlineType::LightHeavy) {
            losses.note("barline styles at repeat ends");
        }
    } else {
        out.right = barline_type_to_rend(barline.kind);
    }

    // Once per measure, however many parts repeat it.
    if score.parts.iter().any(|p| {
        p.measures
            .get(measure_index)
            .is_some_and(|m| m.attributes.tempo.is_some())
    }) {
        // The opening tempo is a tempo mark, later ones changes.
        losses.note(if measure_index == 0 {
            "tempo marks"
        } else {
            "tempo changes"
        });
    }
    let mut first_n = 1;
    let mut directions = Vec::new();
    for (part_index, part) in score.parts.iter().enumerate() {
        let part_n = first_n;
        first_n += u32::from(part.staff_count());
        if let Some(measure) = part.measures.get(measure_index) {
            // Only the first part's barline and navigation marks are written,
            // for all parts.
            if measure.barline != Barline::default() && measure.barline != barline {
                losses.note("barlines differing between parts");
            }
            losses.note_n(
                "navigation marks differing between parts",
                measure
                    .navigation
                    .iter()
                    .filter(|mark| !navigation.contains(mark))
                    .count(),
            );
            if let Some(ts) = measure.attributes.time_signature {
                track.times[part_index] = ts;
            }
            let staves = part_staves(part_n, part, measure, measure_index == 0, losses);
            out.content
                .extend(staves.into_iter().map(MeasureElement::Staff));
            let last = part.staff_count() - 1;
            let unit = f64::from(track.times[part_index].beat_type.max(1));
            for direction in &measure.directions {
                if direction.placement == Placement::Below {
                    losses.note("direction placements");
                }
                directions.push(ControlElement::Dir(Dir {
                    control: att::ControlEvent {
                        startid: None,
                        tstamp: Some(1.0 + direction.position * unit / 4.0),
                        staff: vec![part_n + u32::from(direction.staff.min(last))],
                    },
                    text: direction.text.clone(),
                }));
            }
        }
    }
    out.content
        .extend(directions.into_iter().map(MeasureElement::Control));
    for &mark in navigation {
        out.content
            .push(MeasureElement::Control(repeat_mark(mark, track.beats)));
    }
    out
}

/// A `<repeatMark>` control event on the first staff: segno/coda signs at
/// the first beat, jumps and "Fine" at the closing barline (MEI's
/// `tstamp = meter.count + 1`).
fn repeat_mark(navigation: Navigation, beats: u8) -> ControlElement {
    let (func, text) = navigation_to_repeat_mark(navigation);
    let tstamp = if navigation_at_measure_end(navigation) {
        beats as u32 + 1
    } else {
        1
    };
    ControlElement::RepeatMark(RepeatMark {
        control: att::ControlEvent {
            staff: vec![1],
            tstamp: Some(tstamp as f64),
            startid: None,
        },
        func: Some(func),
        text: text.to_string(),
    })
}

/// A part's `<staff>`s in a measure, one per staff of the part: the
/// voices on each as its layers. Clef, key and meter changes at the
/// measure's start go at the start of each staff's first layer (or
/// straight in the `<staff>` if it has none), clef changes partway
/// through before the event they precede.
fn part_staves(
    first_n: u32,
    part: &Part,
    measure: &Measure,
    is_first_measure: bool,
    losses: &mut LossReport,
) -> Vec<Staff> {
    let last = part.staff_count() - 1;
    (0..=last)
        .map(|staff| {
            // The initial clef/key/meter for measure 1 already live on
            // <staffDef>.
            let mut starts = Vec::new();
            if !is_first_measure {
                if let Some(clef) = measure.attributes.clef_of(staff) {
                    starts.push(LayerElement::Clef(clef_change(clef)));
                }
                if let Some(key) = measure.attributes.key_signature {
                    starts.push(LayerElement::KeySig(key_change(key)));
                }
                if let Some(ts) = measure.attributes.time_signature {
                    starts.push(LayerElement::MeterSig(MeterSig {
                        count: Some(ts.beats),
                        unit: Some(ts.beat_type),
                    }));
                }
            }
            let mut clefs: Vec<ClefChange> = measure
                .clef_changes
                .iter()
                .filter(|c| c.staff.min(last) == staff)
                .copied()
                .collect();
            clefs.sort_by(|a, b| a.position.total_cmp(&b.position));

            let mut content = Vec::new();
            for voice in measure.voices.iter().filter(|v| v.staff.min(last) == staff) {
                let mut layer = std::mem::take(&mut starts);
                let mut writer = LayerWriter {
                    clefs: std::mem::take(&mut clefs),
                    cursor: 0.0,
                    staff: voice.staff,
                    losses,
                };
                writer.items(&voice.events, &mut layer, true, true);
                // Clef changes past the voice's last event.
                for change in writer.clefs.drain(..) {
                    layer.push(LayerElement::Clef(clef_change(change.clef)));
                }
                content.push(StaffElement::Layer(Layer {
                    n: Some(voice.number),
                    content: layer,
                }));
            }
            // A staff without voices still takes its signature changes.
            content.extend(starts.into_iter().filter_map(|element| match element {
                LayerElement::Clef(clef) => Some(StaffElement::Clef(clef)),
                LayerElement::KeySig(key) => Some(StaffElement::KeySig(key)),
                LayerElement::MeterSig(meter) => Some(StaffElement::MeterSig(meter)),
                _ => None,
            }));
            losses.note_n("mid-measure clef changes", clefs.len());
            Staff {
                n: Some(first_n + u32::from(staff)),
                content,
            }
        })
        .collect()
}

fn clef_change(clef: Clef) -> shared::Clef {
    let (shape, line) = clef_to_shape_line(clef);
    let dis = clef_dis(clef);
    shared::Clef {
        shape: Some(shape),
        line: Some(line),
        dis: dis.as_ref().map(|(dis, _)| *dis),
        dis_place: dis.map(|(_, place)| place),
    }
}

fn key_change(key: KeySignature) -> KeySigElement {
    KeySigElement {
        sig: Some(KeySig { fifths: key.fifths }),
        mode: Some(mode_to_attr(key.mode)),
    }
}

/// The beam state of an event: its first note's.
fn beam_of(event: &Event) -> Option<Beam> {
    event.notes().first().and_then(|n| n.beam)
}

/// The last index of the beam group starting at `start`, if one starts
/// there and ends within `events` (rests may sit inside it).
fn beam_end(events: &[Event], start: usize) -> Option<usize> {
    if beam_of(&events[start]) != Some(Beam::Begin) {
        return None;
    }
    for (index, event) in events.iter().enumerate().skip(start + 1) {
        match (event, beam_of(event)) {
            (_, Some(Beam::End)) => return Some(index),
            (Event::Rest(_), _) | (_, Some(Beam::Continue)) => {}
            _ => return None,
        }
    }
    None
}

/// Whether `events[start..=end]` cuts a run of one tuplet in two.
fn splits_tuplet(events: &[Event], start: usize, end: usize) -> bool {
    let tuplet = |index: usize| events.get(index).and_then(|e| e.duration().tuplet);
    (start > 0 && tuplet(start).is_some() && tuplet(start) == tuplet(start - 1))
        || (tuplet(end).is_some() && tuplet(end) == tuplet(end + 1))
}

/// Writes one voice's events into a layer, keeping its time to place clef
/// changes.
struct LayerWriter<'a> {
    /// Clef changes not yet written, in time order.
    clefs: Vec<ClefChange>,
    /// Quarter notes from the measure's start.
    cursor: f64,
    /// The voice's staff, against which cross-staff notes are counted.
    staff: u8,
    losses: &'a mut LossReport,
}

impl LayerWriter<'_> {
    /// `events` as layer elements: beam groups as `<beam>`s (if `beams`),
    /// runs of one tuplet as `<tuplet>`s (if `tuplets`), nested either way
    /// round as long as neither cuts the other.
    fn items(&mut self, events: &[Event], out: &mut Vec<LayerElement>, beams: bool, tuplets: bool) {
        let mut i = 0;
        while i < events.len() {
            if beams
                && let Some(end) = beam_end(events, i)
                && !(tuplets && splits_tuplet(events, i, end))
            {
                let mut content = Vec::new();
                self.items(&events[i..=end], &mut content, false, tuplets);
                out.push(LayerElement::Beam(cmn::Beam { content }));
                i = end + 1;
                continue;
            }
            if tuplets && let Some(tuplet) = events[i].duration().tuplet {
                let run_len = events[i..]
                    .iter()
                    .take_while(|e| e.duration().tuplet == Some(tuplet))
                    .count()
                    .max(1);
                let mut content = Vec::new();
                self.items(&events[i..i + run_len], &mut content, beams, false);
                out.push(LayerElement::Tuplet(cmn::Tuplet {
                    num: Some(tuplet.actual),
                    numbase: Some(tuplet.normal),
                    content,
                }));
                i += run_len;
                continue;
            }
            if beams && beam_of(&events[i]) == Some(Beam::Begin) {
                // Its group crosses a tuplet's edge or never ends.
                self.losses.note("beams");
            }
            self.event(&events[i], out);
            i += 1;
        }
    }

    fn event(&mut self, event: &Event, out: &mut Vec<LayerElement>) {
        while self
            .clefs
            .first()
            .is_some_and(|c| c.position <= self.cursor + 1e-9)
        {
            let change = self.clefs.remove(0);
            out.push(LayerElement::Clef(clef_change(change.clef)));
        }
        if !event.is_grace() {
            self.cursor += event.duration().quarter_length();
        }
        let losses = &mut *self.losses;
        let cross = event
            .notes()
            .iter()
            .filter(|n| n.staff.is_some_and(|s| s != self.staff))
            .count();
        losses.note_n("cross-staff notes", cross);
        match event {
            Event::Note(note) => {
                marking_siblings(note, out);
                out.push(LayerElement::Note(self::note(note, true, losses)));
            }
            Event::Rest(rest) => {
                if let Some(symbol) = &rest.chord_symbol {
                    out.push(harm(symbol));
                }
                if let Some(dynamic) = &rest.dynamic {
                    out.push(LayerElement::Control(ControlElement::Dynam(Dynam {
                        control: att::ControlEvent::default(),
                        text: dynamic_to_text(dynamic),
                    })));
                }
                if let Some(wedge) = rest.wedge {
                    out.push(LayerElement::Control(ControlElement::Hairpin(Hairpin {
                        form: Some(wedge_to_form(wedge)),
                        ..Hairpin::default()
                    })));
                }
                out.push(LayerElement::Rest(self::rest(rest)));
            }
            Event::Chord(notes) => {
                if let Some(first) = notes.first() {
                    marking_siblings(first, out);
                }
                // Only the chord's first note carries its markings.
                for other in notes.iter().skip(1) {
                    if other.chord_symbol.is_some() {
                        losses.note("chord symbols");
                    }
                    if other.dynamic.is_some() {
                        losses.note("dynamics");
                    }
                    if other.wedge.is_some() {
                        losses.note("hairpins");
                    }
                }
                let (dur, dots) = notes
                    .first()
                    .map(|n| (note_value_to_dur(n.duration.base), n.duration.dots))
                    .unwrap_or((data::Duration::Fraction(4), 0));
                out.push(LayerElement::Chord(Chord {
                    dur: Some(dur),
                    dots: Some(dots),
                    content: notes
                        .iter()
                        .map(|n| ChordElement::Note(note(n, false, losses)))
                        .collect(),
                    ..Chord::default()
                }));
            }
        }
    }
}

/// A chord symbol/dynamic/wedge marking is written as its own element
/// immediately before the note/chord it applies to (matching real MEI's
/// control-event style), rather than as an attribute on the note itself.
fn marking_siblings(note: &Note, out: &mut Vec<LayerElement>) {
    if let Some(symbol) = &note.chord_symbol {
        out.push(harm(symbol));
    }
    if let Some(dynamic) = &note.dynamic {
        out.push(LayerElement::Control(ControlElement::Dynam(Dynam {
            control: att::ControlEvent::default(),
            text: dynamic_to_text(dynamic),
        })));
    }
    if let Some(wedge) = note.wedge {
        out.push(LayerElement::Control(ControlElement::Hairpin(Hairpin {
            form: Some(wedge_to_form(wedge)),
            ..Hairpin::default()
        })));
    }
}

/// `<harm>` carries the chord symbol as text, in the shared
/// [`ChordSymbol`] text form.
fn harm(symbol: &ChordSymbol) -> LayerElement {
    LayerElement::Control(ControlElement::Harm(Harm {
        control: att::ControlEvent::default(),
        text: symbol.to_string(),
    }))
}

fn note(note: &Note, with_duration: bool, losses: &mut LossReport) -> shared::Note {
    // `mei_scores` has no slurs or noteheads.
    if note.slur.starts() {
        losses.note("slurs");
    }
    if note.notehead != Notehead::Normal {
        losses.note("noteheads");
    }
    if note.pitch.alter != 0 && alter_to_accid_ges(note.pitch.alter).is_none() {
        losses.note("accidentals beyond double sharps and flats");
    }
    let mut content: Vec<NoteElement> = note
        .articulations
        .iter()
        .map(|articulation| {
            NoteElement::Artic(Artic {
                artic: vec![articulation_to_code(articulation)],
            })
        })
        .collect();
    // Bowings, harmonics and open/stopped marks; the rest are reported.
    content.extend(
        note.technical
            .iter()
            .filter_map(technical_to_code)
            .map(|code| {
                NoteElement::Artic(Artic {
                    artic: vec![code.to_string()],
                })
            }),
    );
    content.extend(
        note.ornaments
            .iter()
            .map(|o| NoteElement::Control(ornament(o))),
    );
    shared::Note {
        pname: Some(step_to_pname(note.pitch.step)),
        oct: Some(note.pitch.octave),
        dur: with_duration.then(|| note_value_to_dur(note.duration.base)),
        dots: with_duration.then_some(note.duration.dots),
        accid_ges: alter_to_accid_ges(note.pitch.alter),
        tie: tie_to_attr(note.tie),
        // An acciaccatura is the slashed grace note.
        grace: note.grace.then_some(if note.grace_slash {
            Grace::Acc
        } else {
            Grace::Unacc
        }),
        // Real MEI's att.fermataPresent shorthand for a `<fermata>` control event.
        fermata: note.fermata.then_some(Place::Above),
        content,
        ..shared::Note::default()
    }
}

fn ornament(ornament: &scores_core::Ornament) -> ControlElement {
    let control = att::ControlEvent::default();
    let form = |upper| {
        Some(if upper {
            OrnamentForm::Upper
        } else {
            OrnamentForm::Lower
        })
    };
    match ornament_to_element(ornament) {
        OrnamentElement::Trill => ControlElement::Trill(Trill { control }),
        OrnamentElement::Mordent { upper } => ControlElement::Mordent(Mordent {
            control,
            form: form(upper),
        }),
        OrnamentElement::Turn { upper } => ControlElement::Turn(Turn {
            control,
            form: form(upper),
        }),
        OrnamentElement::Generic { kind, count } => ControlElement::Ornam(Ornam {
            control,
            r#type: Some(kind),
            count,
        }),
    }
}

fn rest(rest: &Rest) -> shared::Rest {
    shared::Rest {
        dur: Some(note_value_to_dur(rest.duration.base)),
        dots: Some(rest.duration.dots),
        fermata: rest.fermata.then_some(Place::Above),
        ..shared::Rest::default()
    }
}
