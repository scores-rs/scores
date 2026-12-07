//! Builds a `musicxml::elements::ScorePartwise` tree from a [`Score`] and
//! serializes it with the crate's own writer, rather than formatting XML by
//! hand. See the module docs in [`crate`] for what is (and isn't) mapped.

use musicxml::datatypes as dt;
use musicxml::elements as xml;
use scores_core::{
    Arpeggio, Articulation, Barline, BarlineType, Beam, ChordKind, ChordRoot, ChordSymbol, Clef,
    ClefChange, Direction, Duration, Dynamic, Ending, Event, LineStyle, LossReport, Lyric, Measure,
    MeasureAttributes, Mode, Navigation, Note, NoteValue, Notehead, Ornament, Part, Placement,
    Rest, Result, Score, ScoresError, SpanEdge, SpannerKind, Stem, Step, Syllabic, Technical,
    Tempo, Tie, TimeSymbol, Transposition, Voice, Wedge,
};
use scores_core::{Feature, report_unwritten};

/// Divisions (ticks) per quarter note. Chosen so that every base note value
/// (down to a 64th) with up to two augmentation dots, and any tuplet ratio
/// whose denominator divides it, converts to an exact integer.
const DIVISIONS: u32 = 960;

pub fn write(score: &Score, losses: &mut LossReport) -> Result<Vec<u8>> {
    // A score is one piece; MusicXML has no thin-thick-thin barline.
    report_unwritten(
        score,
        |feature| match feature {
            Feature::Barline(kind) => kind != BarlineType::LightHeavyLight,
            Feature::Piece => false,
            _ => true,
        },
        losses,
    );
    let xml_score = build_score(score, losses);
    musicxml::write_partwise_score_data(&xml_score, false, false)
        .map_err(|e| ScoresError::Write(format!("failed to serialize MusicXML: {e}")))
}

fn build_score(score: &Score, losses: &mut LossReport) -> xml::ScorePartwise {
    let part_list = xml::PartList {
        attributes: (),
        content: xml::PartListContents {
            content: score
                .parts
                .iter()
                .map(|part| xml::PartListElement::ScorePart(build_score_part(part)))
                .collect(),
        },
    };

    let creator = |kind: &str, name: &String| xml::Creator {
        attributes: xml::CreatorAttributes {
            r#type: Some(dt::Token(kind.to_string())),
        },
        content: name.clone(),
    };
    let credits = &score.credits;
    let creators: Vec<xml::Creator> = [
        ("composer", &score.composer),
        ("lyricist", &credits.lyricist),
        ("arranger", &credits.arranger),
    ]
    .into_iter()
    .filter_map(|(kind, name)| Some(creator(kind, name.as_ref()?)))
    .collect();
    let rights: Vec<xml::Rights> = credits
        .copyright
        .iter()
        .map(|text| xml::Rights {
            attributes: xml::RightsAttributes { r#type: None },
            content: text.clone(),
        })
        .collect();
    let identification =
        (!creators.is_empty() || !rights.is_empty()).then(|| xml::Identification {
            attributes: (),
            content: xml::IdentificationContents {
                creator: creators,
                rights,
                ..Default::default()
            },
        });
    // The subtitle as a page credit of that type.
    let credit = credits
        .subtitle
        .iter()
        .map(|subtitle| xml::Credit {
            attributes: Default::default(),
            content: xml::CreditContents {
                credit_type: vec![xml::CreditType {
                    attributes: (),
                    content: "subtitle".to_string(),
                }],
                link: Vec::new(),
                bookmark: Vec::new(),
                credit: xml::CreditSubcontents::Text(xml::CreditTextContents {
                    credit_words: Some(xml::CreditWords {
                        attributes: Default::default(),
                        content: subtitle.clone(),
                    }),
                    credit_symbol: None,
                    additional: Vec::new(),
                }),
            },
        })
        .collect();

    xml::ScorePartwise {
        attributes: xml::ScorePartwiseAttributes {
            version: Some(dt::Token("4.0".to_string())),
        },
        content: xml::ScorePartwiseContents {
            work: None,
            movement_number: None,
            movement_title: score.title.clone().map(|title| xml::MovementTitle {
                attributes: (),
                content: title,
            }),
            identification,
            defaults: None,
            credit,
            part_list,
            part: score
                .parts
                .iter()
                .map(|part| build_part(part, losses))
                .collect(),
        },
    }
}

fn build_score_part(part: &Part) -> xml::ScorePart {
    // The part's sound: a score instrument with its MIDI program.
    let instrument_id = format!("{}-I1", part.id);
    let (score_instrument, midi_instrument) = match part.instrument.midi_program {
        Some(program) => (
            vec![xml::ScoreInstrument {
                attributes: xml::ScoreInstrumentAttributes {
                    id: dt::Id(instrument_id.clone()),
                },
                content: xml::ScoreInstrumentContents {
                    instrument_name: xml::InstrumentName {
                        attributes: (),
                        content: part.name.clone().unwrap_or_else(|| part.id.clone()),
                    },
                    instrument_abbreviation: None,
                    instrument_sound: None,
                    solo: None,
                    ensemble: None,
                    virtual_instrument: None,
                },
            }],
            vec![xml::MidiInstrument {
                attributes: xml::MidiInstrumentAttributes {
                    id: dt::IdRef(instrument_id),
                },
                content: xml::MidiInstrumentContents {
                    midi_program: Some(xml::MidiProgram {
                        attributes: (),
                        content: dt::Midi128(program.min(127) + 1),
                    }),
                    ..Default::default()
                },
            }],
        ),
        None => (Vec::new(), Vec::new()),
    };
    xml::ScorePart {
        attributes: xml::ScorePartAttributes {
            id: dt::Id(part.id.clone()),
        },
        content: xml::ScorePartContents {
            identification: None,
            part_link: Vec::new(),
            part_name: xml::PartName {
                attributes: xml::PartNameAttributes::default(),
                content: part.name.clone().unwrap_or_else(|| part.id.clone()),
            },
            part_name_display: None,
            part_abbreviation: part.short_name.clone().map(|name| xml::PartAbbreviation {
                attributes: Default::default(),
                content: name,
            }),
            part_abbreviation_display: None,
            group: Vec::new(),
            score_instrument,
            player: Vec::new(),
            midi_device: Vec::new(),
            midi_instrument,
        },
    }
}

fn build_part(part: &Part, losses: &mut LossReport) -> xml::Part {
    xml::Part {
        attributes: xml::PartAttributes {
            id: dt::IdRef(part.id.clone()),
        },
        content: {
            let stops = ending_stops(&part.measures);
            let mut measures: Vec<xml::Measure> = part
                .measures
                .iter()
                .zip(stops)
                .enumerate()
                .map(|(index, (measure, stop))| {
                    build_measure(measure, index, stop, part.staff_count(), losses)
                })
                .collect();
            if let Some(transpose) = build_transpose(part.instrument.transposition)
                && let Some(xml::MeasureElement::Attributes(attributes)) =
                    measures.first_mut().and_then(|m| {
                        m.content
                            .iter_mut()
                            .find(|e| matches!(e, xml::MeasureElement::Attributes(_)))
                    })
            {
                attributes.content.transpose = vec![transpose];
            }
            if let Some(details) = build_staff_details(part)
                && let Some(xml::MeasureElement::Attributes(attributes)) =
                    measures.first_mut().and_then(|m| {
                        m.content
                            .iter_mut()
                            .find(|e| matches!(e, xml::MeasureElement::Attributes(_)))
                    })
            {
                attributes.content.staff_details = vec![details];
            }
            measures
                .into_iter()
                .map(xml::PartElement::Measure)
                .collect()
        },
    }
}

/// A stringed instrument's tuning (`<staff-tuning>`, line 1 the lowest
/// string) and capo.
fn build_staff_details(part: &Part) -> Option<xml::StaffDetails> {
    if part.tuning.is_empty() && part.capo == 0 {
        return None;
    }
    let strings = part.tuning.len();
    Some(xml::StaffDetails {
        attributes: Default::default(),
        content: xml::StaffDetailsContents {
            staff_lines: (strings > 0).then_some(xml::StaffLines {
                attributes: (),
                content: dt::NonNegativeInteger(strings as u32),
            }),
            staff_tuning: part
                .tuning
                .iter()
                .rev()
                .enumerate()
                .map(|(i, pitch)| xml::StaffTuning {
                    attributes: xml::StaffTuningAttributes {
                        line: dt::StaffLine(i as u8 + 1),
                    },
                    content: xml::StaffTuningContents {
                        tuning_step: xml::TuningStep {
                            attributes: (),
                            content: to_xml_step(pitch.step),
                        },
                        tuning_alter: (pitch.alter != 0).then(|| xml::TuningAlter {
                            attributes: (),
                            content: dt::Semitones(i16::from(pitch.alter)),
                        }),
                        tuning_octave: xml::TuningOctave {
                            attributes: (),
                            content: dt::Octave(pitch.octave.clamp(0, 9) as u8),
                        },
                    },
                })
                .collect(),
            capo: (part.capo > 0).then(|| xml::Capo {
                attributes: (),
                content: dt::NonNegativeInteger(u32::from(part.capo)),
            }),
            ..Default::default()
        },
    })
}

/// For each measure, the ending bracket (if any) whose last measure it is,
/// i.e. that gets its `stop`/`discontinue` on this measure's right barline.
/// A bracket's span is clamped to the part.
fn ending_stops(measures: &[Measure]) -> Vec<Option<&Ending>> {
    let mut stops = vec![None; measures.len()];
    for (start, measure) in measures.iter().enumerate() {
        if let Some(ending) = &measure.barline.ending {
            let last = (start + ending.measures.max(1) as usize - 1).min(measures.len() - 1);
            stops[last] = Some(ending);
        }
    }
    stops
}

/// Multiple voices share one flat MusicXML timeline: after each voice but
/// the last, a `<backup>` rewinds by that voice's total sounding duration
/// so the next voice starts back at the beginning of the measure.
///
/// Segno/Coda marks go at the start of the measure; the jump instructions
/// (D.C./D.S./Fine/To Coda) at its end, where they take effect.
fn build_measure(
    measure: &Measure,
    index: usize,
    ending_stop: Option<&Ending>,
    staves: u8,
    losses: &mut LossReport,
) -> xml::Measure {
    let mut content = Vec::new();
    let attrs = &measure.attributes;

    if let Some(left) = build_left_barline(&measure.barline) {
        content.push(xml::MeasureElement::Barline(left));
    }
    if index == 0
        || attrs.time_signature.is_some()
        || attrs.key_signature.is_some()
        || attrs.clef.is_some()
        || !attrs.lower_clefs.is_empty()
    {
        content.push(xml::MeasureElement::Attributes(build_attributes(
            attrs,
            index == 0,
            (index == 0 && staves > 1).then_some(staves),
        )));
    }
    if let Some(tempo) = attrs.tempo {
        content.push(xml::MeasureElement::Sound(build_tempo_sound(tempo)));
    }
    let at_start = |n: &&Navigation| matches!(n, Navigation::Segno | Navigation::Coda);
    for &navigation in measure.navigation.iter().filter(at_start) {
        content.push(xml::MeasureElement::Direction(build_navigation_direction(
            navigation,
        )));
    }

    if let Some(mark) = &measure.rehearsal_mark {
        content.push(xml::MeasureElement::Direction(rehearsal_direction(mark)));
    }
    // Texts and clef changes go with the first voice on their staff.
    let mut led = std::collections::HashSet::new();
    for (voice_index, voice) in measure.voices.iter().enumerate() {
        if voice_index > 0 {
            let previous = &measure.voices[voice_index - 1];
            let rewind: u32 = previous.events.iter().map(event_divisions).sum();
            content.push(xml::MeasureElement::Backup(build_backup(rewind)));
        }
        let leads = led.insert(voice.staff.min(staves - 1));
        push_voice(voice, measure, leads, staves, &mut content, losses);
    }
    // Staves without a voice still get their texts.
    for staff in (0..staves).filter(|s| !led.contains(s)) {
        let multi = staves > 1;
        for d in measure
            .directions
            .iter()
            .filter(|d| d.staff.min(staves - 1) == staff)
        {
            content.push(xml::MeasureElement::Direction(text_direction(
                d,
                multi.then_some(staff),
            )));
        }
    }

    for &navigation in measure.navigation.iter().filter(|n| !at_start(n)) {
        content.push(xml::MeasureElement::Direction(build_navigation_direction(
            navigation,
        )));
    }
    if let Some(right) = build_right_barline(&measure.barline, ending_stop) {
        content.push(xml::MeasureElement::Barline(right));
    }

    xml::Measure {
        attributes: xml::MeasureAttributes {
            number: dt::Token((measure.number.max(1)).to_string()),
            id: None,
            implicit: None,
            non_controlling: None,
            text: None,
            width: None,
        },
        content,
    }
}

/// One voice of a measure: its events, with the texts and clef changes of
/// its staff when it is that staff's first voice (`leads`), the lines
/// starting and stopping at its notes, and two-note tremolos.
#[allow(clippy::too_many_arguments)]
fn push_voice(
    voice: &Voice,
    measure: &Measure,
    leads: bool,
    staves: u8,
    content: &mut Vec<xml::MeasureElement>,
    losses: &mut LossReport,
) {
    let staff = voice.staff.min(staves - 1);
    let on_staff = |s: u8| s.min(staves - 1) == staff;
    let multi = staves > 1;
    let mut texts: Vec<&Direction> = if leads {
        measure
            .directions
            .iter()
            .filter(|d| on_staff(d.staff))
            .collect()
    } else {
        Vec::new()
    };
    let mut clefs: Vec<&ClefChange> = if leads {
        measure
            .clef_changes
            .iter()
            .filter(|c| on_staff(c.staff))
            .collect()
    } else {
        Vec::new()
    };
    let staff_number = multi.then_some(staff);
    let mut position = 0.0;
    let mut tremolo_stop: Option<u8> = None;
    for event in &voice.events {
        // What happens by this event's start goes before it.
        let (due, later): (Vec<&Direction>, Vec<&Direction>) =
            texts.iter().partition(|d| d.position <= position + 1e-9);
        texts = later;
        for d in due {
            content.push(xml::MeasureElement::Direction(text_direction(
                d,
                staff_number,
            )));
        }
        let (due, later): (Vec<&ClefChange>, Vec<&ClefChange>) =
            clefs.iter().partition(|c| c.position <= position + 1e-9);
        clefs = later;
        for c in due {
            content.push(xml::MeasureElement::Attributes(clef_change(
                c.clef,
                staff_number,
            )));
        }
        let head = event.notes().first();
        if let Some(note) = head {
            for d in spanner_directions(note, SpanEdge::Start, staff_number) {
                content.push(xml::MeasureElement::Direction(d));
            }
        }
        let first = content.len();
        push_event(event, voice.number, content, losses);
        if multi {
            set_staves(&mut content[first..], event, voice.staff, staves);
        }
        let pair = head.and_then(|n| {
            n.ornaments.iter().find_map(|o| match o {
                Ornament::TremoloPair(strokes) => Some(*strokes),
                _ => None,
            })
        });
        if let Some(strokes) = pair {
            mark_tremolo(&mut content[first..], event, strokes, true);
            tremolo_stop = Some(strokes);
        } else if let Some(strokes) = tremolo_stop.take()
            && head.is_some()
        {
            mark_tremolo(&mut content[first..], event, strokes, false);
        }
        if let Some(note) = head {
            for d in spanner_directions(note, SpanEdge::Stop, staff_number) {
                content.push(xml::MeasureElement::Direction(d));
            }
        }
        if !event.is_grace() {
            position += event.duration().quarter_length();
        }
    }
    for d in texts {
        content.push(xml::MeasureElement::Direction(text_direction(
            d,
            staff_number,
        )));
    }
    for c in clefs {
        content.push(xml::MeasureElement::Attributes(clef_change(
            c.clef,
            staff_number,
        )));
    }
}

fn direction_staff(staff: Option<u8>) -> Option<xml::Staff> {
    staff.map(|s| xml::Staff {
        attributes: (),
        content: dt::PositiveInteger(u32::from(s) + 1),
    })
}

fn placement(placement: Placement) -> dt::AboveBelow {
    match placement {
        Placement::Above => dt::AboveBelow::Above,
        Placement::Below => dt::AboveBelow::Below,
    }
}

fn direction(
    types: Vec<xml::DirectionTypeContents>,
    side: Option<dt::AboveBelow>,
    staff: Option<u8>,
) -> xml::Direction {
    xml::Direction {
        attributes: xml::DirectionAttributes {
            placement: side,
            ..Default::default()
        },
        content: xml::DirectionContents {
            direction_type: types
                .into_iter()
                .map(|content| xml::DirectionType {
                    attributes: xml::DirectionTypeAttributes::default(),
                    content,
                })
                .collect(),
            staff: direction_staff(staff),
            ..Default::default()
        },
    }
}

fn words(text: &str) -> xml::DirectionTypeContents {
    xml::DirectionTypeContents::Words(vec![xml::Words {
        attributes: xml::WordsAttributes::default(),
        content: text.to_string(),
    }])
}

fn text_direction(d: &Direction, staff: Option<u8>) -> xml::Direction {
    direction(vec![words(&d.text)], Some(placement(d.placement)), staff)
}

fn rehearsal_direction(mark: &str) -> xml::Direction {
    direction(
        vec![xml::DirectionTypeContents::Rehearsal(vec![
            xml::Rehearsal {
                attributes: xml::RehearsalAttributes::default(),
                content: mark.to_string(),
            },
        ])],
        Some(dt::AboveBelow::Above),
        None,
    )
}

/// A clef change partway through a measure, as an `<attributes>`.
fn clef_change(clef: Clef, staff: Option<u8>) -> xml::Attributes {
    let mut xml_clef = build_clef(clef);
    xml_clef.attributes.number = staff.map(|s| dt::StaffNumber(s + 1));
    xml::Attributes {
        attributes: (),
        content: xml::AttributesContents {
            clef: vec![xml_clef],
            ..Default::default()
        },
    }
}

/// The directions for `note`'s lines (ottavas, pedal, other lines) at
/// `edge`: starts go before the note, stops after it. A pedal stopping and
/// starting again at one note is a pedal change, written with the starts.
fn spanner_directions(note: &Note, edge: SpanEdge, staff: Option<u8>) -> Vec<xml::Direction> {
    let pedal = |e: SpanEdge| {
        note.spanners
            .iter()
            .any(|s| s.edge == e && matches!(s.kind, SpannerKind::Pedal { .. }))
    };
    let change = pedal(SpanEdge::Start) && pedal(SpanEdge::Stop);
    let mut out = Vec::new();
    for spanner in note.spanners.iter().filter(|s| s.edge == edge) {
        let start = edge == SpanEdge::Start;
        match &spanner.kind {
            SpannerKind::Ottava(octaves) => {
                let size = match octaves.unsigned_abs() {
                    1 => 8,
                    2 => 15,
                    _ => 22,
                };
                let r#type = match (start, *octaves > 0) {
                    (false, _) => dt::UpDownStopContinue::Stop,
                    // An 8va shifts the notes it spans down onto the staff.
                    (true, true) => dt::UpDownStopContinue::Down,
                    (true, false) => dt::UpDownStopContinue::Up,
                };
                let side = if *octaves > 0 {
                    dt::AboveBelow::Above
                } else {
                    dt::AboveBelow::Below
                };
                out.push(direction(
                    vec![xml::DirectionTypeContents::OctaveShift(xml::OctaveShift {
                        attributes: xml::OctaveShiftAttributes {
                            r#type,
                            color: None,
                            dash_length: None,
                            default_x: None,
                            default_y: None,
                            font_family: None,
                            font_size: None,
                            font_style: None,
                            font_weight: None,
                            id: None,
                            number: Some(dt::NumberLevel(1)),
                            relative_x: None,
                            relative_y: None,
                            size: Some(dt::PositiveInteger(size)),
                            space_length: None,
                        },
                        content: (),
                    })],
                    Some(side),
                    staff,
                ));
            }
            SpannerKind::Pedal { line } => {
                let r#type = match (start, change) {
                    (true, true) => dt::PedalType::Change,
                    (false, true) => continue,
                    (true, false) => dt::PedalType::Start,
                    (false, false) => dt::PedalType::Stop,
                };
                let yes_no = |b: bool| Some(if b { dt::YesNo::Yes } else { dt::YesNo::No });
                out.push(direction(
                    vec![xml::DirectionTypeContents::Pedal(xml::Pedal {
                        attributes: xml::PedalAttributes {
                            r#type,
                            abbreviated: None,
                            color: None,
                            default_x: None,
                            default_y: None,
                            font_family: None,
                            font_size: None,
                            font_style: None,
                            font_weight: None,
                            id: None,
                            line: yes_no(*line),
                            number: None,
                            relative_x: None,
                            relative_y: None,
                            sign: yes_no(!*line),
                        },
                        content: (),
                    })],
                    Some(dt::AboveBelow::Below),
                    staff,
                ));
            }
            SpannerKind::Line { style, text } => {
                let r#type = if start {
                    dt::StartStopContinue::Start
                } else {
                    dt::StartStopContinue::Stop
                };
                let line = match style {
                    LineStyle::Dashed => xml::DirectionTypeContents::Dashes(xml::Dashes {
                        attributes: xml::DashesAttributes {
                            r#type,
                            color: None,
                            dash_length: None,
                            default_x: None,
                            default_y: None,
                            id: None,
                            number: Some(dt::NumberLevel(1)),
                            relative_x: None,
                            relative_y: None,
                            space_length: None,
                        },
                        content: (),
                    }),
                    LineStyle::Solid | LineStyle::Dotted => {
                        xml::DirectionTypeContents::Bracket(xml::Bracket {
                            attributes: xml::BracketAttributes {
                                line_end: dt::LineEnd::None,
                                r#type,
                                color: None,
                                dash_length: None,
                                default_x: None,
                                default_y: None,
                                end_length: None,
                                id: None,
                                line_type: Some(if *style == LineStyle::Dotted {
                                    dt::LineType::Dotted
                                } else {
                                    dt::LineType::Solid
                                }),
                                number: Some(dt::NumberLevel(1)),
                                relative_x: None,
                                relative_y: None,
                                space_length: None,
                            },
                            content: (),
                        })
                    }
                };
                let mut types = Vec::new();
                if start && let Some(text) = text {
                    types.push(words(text));
                }
                types.push(line);
                out.push(direction(types, Some(dt::AboveBelow::Above), staff));
            }
            SpannerKind::Glissando { .. } => {}
        }
    }
    out
}

/// Marks the first `<note>` just written for `event` as one end of a
/// two-note tremolo of `strokes`: drawn at twice its value (a 2:1 time
/// modification keeps its duration).
fn mark_tremolo(written: &mut [xml::MeasureElement], event: &Event, strokes: u8, start: bool) {
    let duration = event.duration();
    for note in written.iter_mut().filter_map(|e| match e {
        xml::MeasureElement::Note(note) => Some(note),
        _ => None,
    }) {
        if let Some(longer) = duration.base.longer()
            && duration.tuplet.is_none()
        {
            note.content.r#type = Some(xml::Type {
                attributes: xml::TypeAttributes::default(),
                content: to_note_type_value(longer),
            });
            note.content.time_modification = Some(xml::TimeModification {
                attributes: (),
                content: xml::TimeModificationContents {
                    actual_notes: xml::ActualNotes {
                        attributes: (),
                        content: dt::NonNegativeInteger(2),
                    },
                    normal_notes: xml::NormalNotes {
                        attributes: (),
                        content: dt::NonNegativeInteger(1),
                    },
                    normal_type: None,
                    normal_dot: Vec::new(),
                },
            });
        }
        let tremolo = xml::OrnamentType::Tremolo(xml::Tremolo {
            attributes: xml::TremoloAttributes {
                r#type: Some(if start {
                    dt::TremoloType::Start
                } else {
                    dt::TremoloType::Stop
                }),
                ..Default::default()
            },
            content: dt::TremoloMarks(strokes.clamp(1, 8)),
        });
        let ornaments = xml::NotationContentTypes::Ornaments(xml::Ornaments {
            attributes: xml::OrnamentsAttributes::default(),
            content: xml::OrnamentContents {
                ornaments: vec![tremolo],
                accidental_mark: Vec::new(),
            },
        });
        push_notations(&mut note.content, vec![ornaments]);
    }
}

/// Puts the `<staff>` of `event`'s notes (or rest) on the `<note>`s just
/// written for it: the note's own staff or its voice's (clamped to the
/// part's).
fn set_staves(written: &mut [xml::MeasureElement], event: &Event, voice_staff: u8, staves: u8) {
    let notes = written.iter_mut().filter_map(|e| match e {
        xml::MeasureElement::Note(note) => Some(note),
        _ => None,
    });
    let own = event.notes().iter().map(|n| n.staff.unwrap_or(voice_staff));
    let staffs = own.chain(std::iter::repeat(voice_staff));
    for (note, staff) in notes.zip(staffs) {
        note.content.staff = Some(xml::Staff {
            attributes: (),
            content: dt::PositiveInteger(u32::from(staff.min(staves - 1)) + 1),
        });
    }
}

/// A grace note's declared duration is nominal (it borrows no real time),
/// so it contributes nothing to how far a `<backup>` needs to rewind.
fn event_divisions(event: &Event) -> u32 {
    match event {
        Event::Rest(rest) => sounding_divisions(&rest.duration),
        Event::Note(note) => event_divisions_of_note(note),
        Event::Chord(notes) => notes.first().map(event_divisions_of_note).unwrap_or(0),
    }
}

fn event_divisions_of_note(note: &Note) -> u32 {
    if note.grace {
        0
    } else {
        sounding_divisions(&note.duration)
    }
}

fn push_event(
    event: &Event,
    voice_number: u8,
    content: &mut Vec<xml::MeasureElement>,
    losses: &mut LossReport,
) {
    // `<harmony>` precedes the note/rest it sits over.
    if let Some(symbol) = event.chord_symbol() {
        content.push(xml::MeasureElement::Harmony(build_harmony(symbol)));
    }
    match event {
        Event::Note(note) => {
            if let Some(direction) = build_marking_direction(note.dynamic.as_ref(), note.wedge) {
                content.push(xml::MeasureElement::Direction(direction));
            }
            content.push(xml::MeasureElement::Note(build_note(
                note,
                false,
                voice_number,
                losses,
            )));
        }
        Event::Rest(rest) => {
            if let Some(direction) = build_marking_direction(rest.dynamic.as_ref(), rest.wedge) {
                content.push(xml::MeasureElement::Direction(direction));
            }
            content.push(xml::MeasureElement::Note(build_rest(rest, voice_number)))
        }
        Event::Chord(notes) => {
            for (i, note) in notes.iter().enumerate() {
                if i == 0 {
                    if let Some(direction) =
                        build_marking_direction(note.dynamic.as_ref(), note.wedge)
                    {
                        content.push(xml::MeasureElement::Direction(direction));
                    }
                } else {
                    // Only the chord's first note carries its markings.
                    if note.dynamic.is_some() {
                        losses.note("dynamics");
                    }
                    if note.wedge.is_some() {
                        losses.note("hairpins");
                    }
                    if note.chord_symbol.is_some() {
                        losses.note("chord symbols");
                    }
                }
                content.push(xml::MeasureElement::Note(build_note(
                    note,
                    i > 0,
                    voice_number,
                    losses,
                )));
            }
        }
    }
}

fn build_marking_direction(
    dynamic: Option<&Dynamic>,
    wedge: Option<Wedge>,
) -> Option<xml::Direction> {
    let mut direction_types = Vec::new();
    if let Some(dynamic) = dynamic
        && let Some(dynamics_type) = dynamic_to_xml(dynamic)
    {
        direction_types.push(xml::DirectionType {
            attributes: xml::DirectionTypeAttributes::default(),
            content: xml::DirectionTypeContents::Dynamics(vec![xml::Dynamics {
                attributes: xml::DynamicsAttributes::default(),
                content: vec![dynamics_type],
            }]),
        });
    }
    if let Some(wedge) = wedge {
        direction_types.push(xml::DirectionType {
            attributes: xml::DirectionTypeAttributes::default(),
            content: xml::DirectionTypeContents::Wedge(wedge_to_xml(wedge)),
        });
    }
    if direction_types.is_empty() {
        return None;
    }
    Some(xml::Direction {
        attributes: xml::DirectionAttributes::default(),
        content: xml::DirectionContents {
            direction_type: direction_types,
            ..Default::default()
        },
    })
}

/// A chord symbol as a single `<harmony>` harmony-chord. "N.C." is kind
/// `none`; it still gets a (meaningless) root, since the `musicxml` crate
/// only recognizes a harmony-chord that has one. [`ChordKind::Other`] is
/// kind `other` with its suffix as the display `text`.
fn build_harmony(symbol: &ChordSymbol) -> xml::Harmony {
    let (kind, text) = chord_kind_to_xml(&symbol.kind);
    xml::Harmony {
        attributes: xml::HarmonyAttributes::default(),
        content: xml::HarmonyContents {
            harmony: vec![xml::HarmonySubcontents {
                root: Some(xml::Root {
                    attributes: (),
                    content: xml::RootContents {
                        root_step: xml::RootStep {
                            attributes: xml::RootStepAttributes::default(),
                            content: to_xml_step(symbol.root.step),
                        },
                        root_alter: (symbol.root.alter != 0).then(|| xml::RootAlter {
                            attributes: xml::RootAlterAttributes::default(),
                            content: dt::Semitones(symbol.root.alter as i16),
                        }),
                    },
                }),
                numeral: None,
                function: None,
                kind: xml::Kind {
                    attributes: xml::KindAttributes {
                        text: text.map(|t| dt::Token(t.to_string())),
                        ..Default::default()
                    },
                    content: kind,
                },
                inversion: None,
                bass: symbol
                    .bass
                    .filter(|_| symbol.kind != ChordKind::NoChord)
                    .map(build_bass),
                degree: Vec::new(),
            }],
            ..Default::default()
        },
    }
}

fn build_bass(bass: ChordRoot) -> xml::Bass {
    xml::Bass {
        attributes: xml::BassAttributes::default(),
        content: xml::BassContents {
            bass_separator: None,
            bass_step: xml::BassStep {
                attributes: xml::BassStepAttributes::default(),
                content: to_xml_step(bass.step),
            },
            bass_alter: (bass.alter != 0).then(|| xml::BassAlter {
                attributes: xml::BassAlterAttributes::default(),
                content: dt::Semitones(bass.alter as i16),
            }),
        },
    }
}

/// The `kind-value` for a [`ChordKind`], plus the display `text` for the
/// kinds that need one.
fn chord_kind_to_xml(kind: &ChordKind) -> (dt::KindValue, Option<&str>) {
    use dt::KindValue as K;
    let value = match kind {
        ChordKind::Major => K::Major,
        ChordKind::Minor => K::Minor,
        ChordKind::Augmented => K::Augmented,
        ChordKind::Diminished => K::Diminished,
        ChordKind::Dominant => K::Dominant,
        ChordKind::MajorSeventh => K::MajorSeventh,
        ChordKind::MinorSeventh => K::MinorSeventh,
        ChordKind::DiminishedSeventh => K::DiminishedSeventh,
        ChordKind::AugmentedSeventh => K::AugmentedSeventh,
        ChordKind::HalfDiminished => K::HalfDiminished,
        ChordKind::MajorMinor => K::MajorMinor,
        ChordKind::MajorSixth => K::MajorSixth,
        ChordKind::MinorSixth => K::MinorSixth,
        ChordKind::DominantNinth => K::DominantNinth,
        ChordKind::MajorNinth => K::MajorNinth,
        ChordKind::MinorNinth => K::MinorNinth,
        ChordKind::Dominant11th => K::Dominant11th,
        ChordKind::Major11th => K::Major11th,
        ChordKind::Minor11th => K::Minor11th,
        ChordKind::Dominant13th => K::Dominant13th,
        ChordKind::Major13th => K::Major13th,
        ChordKind::Minor13th => K::Minor13th,
        ChordKind::SuspendedSecond => K::SuspendedSecond,
        ChordKind::SuspendedFourth => K::SuspendedFourth,
        ChordKind::Power => K::Power,
        ChordKind::NoChord => return (K::None, Some("N.C.")),
        ChordKind::Other(suffix) => return (K::Other, Some(suffix)),
    };
    (value, None)
}

fn build_tempo_sound(tempo: Tempo) -> xml::Sound {
    xml::Sound {
        attributes: sound_attributes_with_tempo(tempo.bpm as f64),
        content: xml::SoundContents::default(),
    }
}

/// A navigation mark is written twice over, as is conventional: a visible
/// `<segno>`/`<coda>` symbol or `<words>` text for notation programs, plus
/// a `<sound>` with the matching playback attributes.
fn build_navigation_direction(navigation: Navigation) -> xml::Direction {
    let direction_type = match navigation {
        Navigation::Segno => xml::DirectionTypeContents::Segno(vec![xml::Segno {
            attributes: xml::SegnoAttributes::default(),
            content: (),
        }]),
        Navigation::Coda => xml::DirectionTypeContents::Coda(vec![xml::Coda {
            attributes: xml::CodaAttributes::default(),
            content: (),
        }]),
        other => xml::DirectionTypeContents::Words(vec![xml::Words {
            attributes: xml::WordsAttributes::default(),
            content: navigation_text(other).to_string(),
        }]),
    };
    xml::Direction {
        attributes: xml::DirectionAttributes {
            placement: Some(dt::AboveBelow::Above),
            ..Default::default()
        },
        content: xml::DirectionContents {
            direction_type: vec![xml::DirectionType {
                attributes: xml::DirectionTypeAttributes::default(),
                content: direction_type,
            }],
            sound: build_navigation_sound(navigation),
            ..Default::default()
        },
    }
}

fn navigation_text(navigation: Navigation) -> &'static str {
    match navigation {
        Navigation::Segno => "Segno",
        Navigation::Coda => "Coda",
        Navigation::DaCapo => "D.C.",
        Navigation::DaCapoAlFine => "D.C. al Fine",
        Navigation::DaCapoAlCoda => "D.C. al Coda",
        Navigation::DalSegno => "D.S.",
        Navigation::DalSegnoAlFine => "D.S. al Fine",
        Navigation::DalSegnoAlCoda => "D.S. al Coda",
        Navigation::Fine => "Fine",
        Navigation::ToCoda => "To Coda",
    }
}

fn build_navigation_sound(navigation: Navigation) -> Option<xml::Sound> {
    use scores_core::Navigation as N;
    let mut attrs = empty_sound_attributes();
    match navigation {
        N::DaCapo => attrs.dacapo = Some(dt::YesNo::Yes),
        N::DaCapoAlFine => {
            attrs.dacapo = Some(dt::YesNo::Yes);
            attrs.fine = Some(dt::Token("yes".to_string()));
        }
        N::DaCapoAlCoda => {
            attrs.dacapo = Some(dt::YesNo::Yes);
            attrs.tocoda = Some(dt::Token("coda1".to_string()));
        }
        N::DalSegno => attrs.dalsegno = Some(dt::Token("segno1".to_string())),
        N::DalSegnoAlFine => {
            attrs.dalsegno = Some(dt::Token("segno1".to_string()));
            attrs.fine = Some(dt::Token("yes".to_string()));
        }
        N::DalSegnoAlCoda => {
            attrs.dalsegno = Some(dt::Token("segno1".to_string()));
            attrs.tocoda = Some(dt::Token("coda1".to_string()));
        }
        N::Fine => attrs.fine = Some(dt::Token("yes".to_string())),
        N::ToCoda => attrs.tocoda = Some(dt::Token("coda1".to_string())),
        N::Segno => attrs.segno = Some(dt::Token("segno1".to_string())),
        N::Coda => attrs.coda = Some(dt::Token("coda1".to_string())),
    }
    Some(xml::Sound {
        attributes: attrs,
        content: xml::SoundContents::default(),
    })
}

fn sound_attributes_with_tempo(bpm: f64) -> xml::SoundAttributes {
    let mut attrs = empty_sound_attributes();
    attrs.tempo = Some(dt::NonNegativeDecimal(bpm.max(0.0)));
    attrs
}

/// `SoundAttributes` has ~20 cosmetic/playback fields and doesn't derive
/// `Default` (despite all of them being optional), so this fills them in
/// once.
fn empty_sound_attributes() -> xml::SoundAttributes {
    xml::SoundAttributes {
        coda: None,
        dacapo: None,
        dalsegno: None,
        damper_pedal: None,
        divisions: None,
        dynamics: None,
        elevation: None,
        fine: None,
        forward_repeat: None,
        id: None,
        pan: None,
        pizzicato: None,
        segno: None,
        soft_pedal: None,
        sostenuto_pedal: None,
        tempo: None,
        time_only: None,
        tocoda: None,
    }
}

fn build_backup(divisions: u32) -> xml::Backup {
    xml::Backup {
        attributes: (),
        content: xml::BackupContents {
            duration: xml::Duration {
                attributes: (),
                content: dt::PositiveDivisions(divisions),
            },
            footnote: None,
            level: None,
        },
    }
}

/// The left barline carries a forward repeat and/or the start of an ending
/// bracket (MusicXML starts endings on the left and stops them on the right).
fn build_left_barline(barline: &Barline) -> Option<xml::Barline> {
    let repeat = barline.repeat_start.then_some(xml::Repeat {
        attributes: xml::RepeatAttributes {
            direction: dt::BackwardForward::Forward,
            after_jump: None,
            times: None,
            winged: None,
        },
        content: (),
    });
    let ending = barline
        .ending
        .as_ref()
        .map(|e| ending_to_xml(&e.numbers, dt::StartStopDiscontinue::Start));
    if repeat.is_none() && ending.is_none() {
        return None;
    }
    Some(xml::Barline {
        attributes: xml::BarlineAttributes {
            location: Some(dt::RightLeftMiddle::Left),
            ..Default::default()
        },
        content: xml::BarlineContents {
            repeat,
            ending,
            ..Default::default()
        },
    })
}

/// `ending_stop` is the bracket ending on this measure (see
/// [`ending_stops`]): `stop` (closed hook) or `discontinue` (open).
fn build_right_barline(barline: &Barline, ending_stop: Option<&Ending>) -> Option<xml::Barline> {
    let bar_style = (barline.kind != BarlineType::Regular).then(|| xml::BarStyle {
        attributes: xml::BarStyleAttributes::default(),
        content: barline_type_to_xml(barline.kind),
    });
    let repeat = barline.repeat_end.map(|times| xml::Repeat {
        attributes: xml::RepeatAttributes {
            direction: dt::BackwardForward::Backward,
            after_jump: None,
            times: Some(dt::NonNegativeInteger(times)),
            winged: None,
        },
        content: (),
    });
    let ending = ending_stop.map(|e| {
        let kind = if e.closed {
            dt::StartStopDiscontinue::Stop
        } else {
            dt::StartStopDiscontinue::Discontinue
        };
        ending_to_xml(&e.numbers, kind)
    });

    if bar_style.is_none() && repeat.is_none() && ending.is_none() {
        return None;
    }
    Some(xml::Barline {
        attributes: xml::BarlineAttributes {
            location: Some(dt::RightLeftMiddle::Right),
            ..Default::default()
        },
        content: xml::BarlineContents {
            bar_style,
            repeat,
            ending,
            ..Default::default()
        },
    })
}

/// The element's text is what gets printed on the bracket (`1.`, `1, 2.`);
/// only a start needs it, but it is harmless on the stop.
fn ending_to_xml(numbers: &[u8], kind: dt::StartStopDiscontinue) -> xml::Ending {
    let numbers: Vec<String> = numbers.iter().map(u8::to_string).collect();
    let text = if kind == dt::StartStopDiscontinue::Start && !numbers.is_empty() {
        format!("{}.", numbers.join(", "))
    } else {
        String::new()
    };
    xml::Ending {
        attributes: xml::EndingAttributes {
            number: dt::EndingNumber(numbers.join(",")),
            r#type: kind,
            color: None,
            default_x: None,
            default_y: None,
            end_length: None,
            font_family: None,
            font_size: None,
            font_style: None,
            font_weight: None,
            print_object: None,
            relative_x: None,
            relative_y: None,
            system: None,
            text_x: None,
            text_y: None,
        },
        content: text,
    }
}

fn barline_type_to_xml(kind: BarlineType) -> dt::BarStyle {
    match kind {
        BarlineType::Regular => dt::BarStyle::Regular,
        BarlineType::Dotted => dt::BarStyle::Dotted,
        BarlineType::Dashed => dt::BarStyle::Dashed,
        BarlineType::Heavy => dt::BarStyle::Heavy,
        BarlineType::LightLight => dt::BarStyle::LightLight,
        BarlineType::LightHeavy => dt::BarStyle::LightHeavy,
        BarlineType::HeavyLight => dt::BarStyle::HeavyLight,
        BarlineType::HeavyHeavy => dt::BarStyle::HeavyHeavy,
        // MusicXML has no thin-thick-thin barline: the double is closest.
        BarlineType::LightHeavyLight => dt::BarStyle::LightLight,
        BarlineType::Tick => dt::BarStyle::Tick,
        BarlineType::Short => dt::BarStyle::Short,
        BarlineType::NoBarline => dt::BarStyle::None,
    }
}

fn build_attributes(
    attrs: &MeasureAttributes,
    include_divisions: bool,
    staves: Option<u8>,
) -> xml::Attributes {
    let mut content = xml::AttributesContents::default();
    content.staves = staves.map(|n| xml::Staves {
        attributes: (),
        content: dt::NonNegativeInteger(u32::from(n)),
    });
    if include_divisions {
        content.divisions = Some(xml::Divisions {
            attributes: (),
            content: dt::PositiveDivisions(DIVISIONS),
        });
    }
    if let Some(key) = attrs.key_signature {
        content.key = vec![xml::Key {
            attributes: xml::KeyAttributes::default(),
            content: xml::KeyContents::Explicit(xml::ExplicitKeyContents {
                cancel: None,
                fifths: xml::Fifths {
                    attributes: (),
                    content: dt::Fifths(key.fifths),
                },
                mode: Some(xml::Mode {
                    attributes: (),
                    content: to_xml_mode(key.mode),
                }),
                key_octave: Vec::new(),
            }),
        }];
    }
    if let Some(ts) = attrs.time_signature {
        let pair = |beats: String, beat_type: u8| xml::TimeBeatContents {
            beats: xml::Beats {
                attributes: (),
                content: beats,
            },
            beat_type: xml::BeatType {
                attributes: (),
                content: beat_type.to_string(),
            },
        };
        // A composite meter: 3+2/8 as one numerator, 3/8+2/4 as pairs.
        let beats = match ts.composite {
            Some(c) if c.shares_beat_type() => {
                let sum: Vec<String> = c.groups().iter().map(|g| g.0.to_string()).collect();
                vec![pair(sum.join("+"), c.groups()[0].1)]
            }
            Some(c) => c
                .groups()
                .iter()
                .map(|&(b, t)| pair(b.to_string(), t))
                .collect(),
            None => vec![pair(ts.beats.to_string(), ts.beat_type)],
        };
        content.time = vec![xml::Time {
            attributes: xml::TimeAttributes {
                symbol: match ts.symbol {
                    TimeSymbol::Numbers => None,
                    TimeSymbol::Common => Some(dt::TimeSymbol::Common),
                    TimeSymbol::Cut => Some(dt::TimeSymbol::Cut),
                    TimeSymbol::SingleNumber => Some(dt::TimeSymbol::SingleNumber),
                },
                ..Default::default()
            },
            content: xml::TimeContents {
                beats,
                ..Default::default()
            },
        }];
    }
    let multi = staves.is_some() || !attrs.lower_clefs.is_empty();
    let clefs = attrs.clef.map(|c| (0, c)).into_iter();
    content.clef = clefs
        .chain(attrs.lower_clefs.iter().copied())
        .map(|(staff, clef)| {
            let mut xml_clef = build_clef(clef);
            if multi {
                xml_clef.attributes.number = Some(dt::StaffNumber(staff + 1));
            }
            xml_clef
        })
        .collect();
    xml::Attributes {
        attributes: (),
        content,
    }
}

/// A transposing part's `<transpose>`, with whole octaves split off into
/// `<octave-change>` the way notation programs write it (a tenor
/// saxophone: diatonic -1, chromatic -2, octave-change -1).
fn build_transpose(transposition: Transposition) -> Option<xml::Transpose> {
    if transposition.is_none() {
        return None;
    }
    let octaves = transposition.chromatic / 12;
    Some(xml::Transpose {
        attributes: xml::TransposeAttributes::default(),
        content: xml::TransposeContents {
            diatonic: Some(xml::Diatonic {
                attributes: (),
                content: i16::from(transposition.diatonic - 7 * octaves),
            }),
            chromatic: xml::Chromatic {
                attributes: (),
                content: dt::Semitones(i16::from(transposition.chromatic - 12 * octaves)),
            },
            octave_change: (octaves != 0).then_some(xml::OctaveChange {
                attributes: (),
                content: octaves,
            }),
            double: None,
        },
    })
}

fn build_clef(clef: Clef) -> xml::Clef {
    let (sign, line) = match (clef, clef.sign_and_line()) {
        (_, Some(('G', line))) => (dt::ClefSign::G, line),
        (_, Some(('F', line))) => (dt::ClefSign::F, line),
        (_, Some((_, line))) => (dt::ClefSign::C, line),
        (Clef::Tab, None) => (dt::ClefSign::TAB, 5),
        (Clef::Blank, None) => (dt::ClefSign::None, 2),
        _ => (dt::ClefSign::Percussion, 2),
    };
    let octave = clef.octave_change();
    xml::Clef {
        attributes: xml::ClefAttributes::default(),
        content: xml::ClefContents {
            sign: xml::Sign {
                attributes: (),
                content: sign,
            },
            line: Some(xml::Line {
                attributes: (),
                content: dt::StaffLinePosition(i16::from(line)),
            }),
            clef_octave_change: (octave != 0).then_some(xml::ClefOctaveChange {
                attributes: (),
                content: octave,
            }),
        },
    }
}

fn build_note(note: &Note, is_chord: bool, voice_number: u8, losses: &mut LossReport) -> xml::Note {
    if !(0..=9).contains(&note.pitch.octave) {
        losses.note("notes outside octaves 0 to 9, clamped");
    }
    if note.grace && note.duration.tuplet.is_some() {
        losses.note("tuplets on grace notes");
    }
    let tie = xml_ties(note.tie);
    let mut xml_note = if note.grace {
        build_grace_note(note, is_chord, voice_number, tie)
    } else {
        build_normal_note(
            xml::AudibleType::Pitch(xml_pitch(&note.pitch)),
            &note.duration,
            tie,
            is_chord,
            voice_number,
            note.fermata,
            &note.articulations,
            &note.ornaments,
        )
    };
    // A chord's stem and beam are its first note's.
    if !is_chord {
        set_beam_and_stem(&mut xml_note.content, note);
    }
    add_note_marks(&mut xml_note.content, note, is_chord, losses);
    xml_note
}

/// What [`build_normal_note`]/[`build_grace_note`] leave out: notehead,
/// grace slash, cue size, lyrics, slurs, technical marks (and tablature
/// string and fret), arpeggio and glissandos. A chord's lyrics, slurs,
/// technical marks, arpeggio and glissandos are its first note's.
fn add_note_marks(
    content: &mut xml::NoteContents,
    note: &Note,
    is_chord: bool,
    losses: &mut LossReport,
) {
    if let Some(value) = notehead_to_xml(note.notehead) {
        content.notehead = Some(xml::Notehead {
            attributes: xml::NoteheadAttributes::default(),
            content: value,
        });
    }
    if let xml::NoteType::Grace(grace) = &mut content.info
        && note.grace_slash
    {
        grace.grace.attributes.slash = Some(dt::YesNo::Yes);
    }
    if note.cue && !note.grace {
        make_cue(content, losses);
    }
    let mut items = Vec::new();
    // Technical marks and, per note, where it is played.
    let mut technical: Vec<xml::TechnicalContents> = Vec::new();
    if !is_chord {
        technical.extend(
            note.technical
                .iter()
                .filter_map(|t| technical_to_xml(t, note.tab.is_some())),
        );
    }
    if let Some(tab) = note.tab {
        technical.push(xml::TechnicalContents::StringNumber(xml::StringNumber {
            attributes: Default::default(),
            content: dt::StringNumber(tab.string),
        }));
        technical.push(xml::TechnicalContents::Fret(xml::Fret {
            attributes: Default::default(),
            content: dt::NonNegativeInteger(u32::from(tab.fret)),
        }));
    }
    if !technical.is_empty() {
        items.push(xml::NotationContentTypes::Technical(xml::Technical {
            attributes: Default::default(),
            content: technical,
        }));
    }
    if !is_chord {
        if note.slur.stops() {
            items.push(slur_to_xml(dt::StartStopContinue::Stop, None));
        }
        if note.slur.starts() {
            let line = match note.slur_style {
                LineStyle::Solid => None,
                LineStyle::Dotted => Some(dt::LineType::Dotted),
                LineStyle::Dashed => Some(dt::LineType::Dashed),
            };
            items.push(slur_to_xml(dt::StartStopContinue::Start, line));
        }
        if let Some(arpeggio) = note.arpeggio {
            items.push(xml::NotationContentTypes::Arpeggiate(xml::Arpeggiate {
                attributes: xml::ArpeggiateAttributes {
                    direction: match arpeggio {
                        Arpeggio::Plain => None,
                        Arpeggio::Up => Some(dt::UpDown::Up),
                        Arpeggio::Down => Some(dt::UpDown::Down),
                    },
                    ..Default::default()
                },
                content: (),
            }));
        }
        for spanner in &note.spanners {
            if let SpannerKind::Glissando { wavy } = spanner.kind {
                let r#type = match spanner.edge {
                    SpanEdge::Start => dt::StartStop::Start,
                    SpanEdge::Stop => dt::StartStop::Stop,
                };
                items.push(glissando_to_xml(r#type, wavy));
            }
        }
        content.lyric = note
            .lyrics
            .iter()
            .map(|l| lyric_to_xml(l, losses))
            .collect();
    }
    push_notations(content, items);
}

/// Adds `items` to the note's (first) `<notations>`.
fn push_notations(content: &mut xml::NoteContents, items: Vec<xml::NotationContentTypes>) {
    if items.is_empty() {
        return;
    }
    match content.notations.first_mut() {
        Some(block) => block.content.notations.extend(items),
        None => content.notations.push(xml::Notations {
            attributes: xml::NotationsAttributes::default(),
            content: xml::NotationsContents {
                footnote: None,
                level: None,
                notations: items,
            },
        }),
    }
}

/// Turns a normal note into a cue note (MusicXML's cue notes have no
/// ties).
fn make_cue(content: &mut xml::NoteContents, losses: &mut LossReport) {
    let xml::NoteType::Normal(normal) = &mut content.info else {
        return;
    };
    if !normal.tie.is_empty() {
        losses.note("ties on cue notes");
    }
    let placeholder = xml::AudibleType::Rest(xml::Rest {
        attributes: xml::RestAttributes::default(),
        content: xml::RestContents {
            display_step: None,
            display_octave: None,
        },
    });
    let cue = xml::CueInfo {
        cue: xml::Cue {
            attributes: (),
            content: (),
        },
        chord: normal.chord.take(),
        audible: std::mem::replace(&mut normal.audible, placeholder),
        duration: xml::Duration {
            attributes: (),
            content: dt::PositiveDivisions(normal.duration.content.0),
        },
    };
    content.info = xml::NoteType::Cue(cue);
}

fn notehead_to_xml(notehead: Notehead) -> Option<dt::NoteheadValue> {
    Some(match notehead {
        Notehead::Normal => return None,
        Notehead::Cross => dt::NoteheadValue::X,
        Notehead::CircledCross => dt::NoteheadValue::CircleX,
        Notehead::Diamond => dt::NoteheadValue::Diamond,
        Notehead::Triangle => dt::NoteheadValue::Triangle,
        Notehead::Square => dt::NoteheadValue::Square,
        Notehead::Slash => dt::NoteheadValue::Slash,
    })
}

/// A technical mark; a string number on a note with a tablature position
/// is that position's (written with it).
fn technical_to_xml(technical: &Technical, tabbed: bool) -> Option<xml::TechnicalContents> {
    use xml::TechnicalContents as T;
    Some(match technical {
        Technical::UpBow => T::UpBow(xml::UpBow {
            attributes: Default::default(),
            content: (),
        }),
        Technical::DownBow => T::DownBow(xml::DownBow {
            attributes: Default::default(),
            content: (),
        }),
        Technical::Harmonic => T::Harmonic(xml::Harmonic {
            attributes: Default::default(),
            content: Default::default(),
        }),
        Technical::OpenString => T::OpenString(xml::OpenString {
            attributes: Default::default(),
            content: (),
        }),
        Technical::Stopped => T::Stopped(xml::Stopped {
            attributes: Default::default(),
            content: (),
        }),
        Technical::Fingering(finger) => T::Fingering(xml::Fingering {
            attributes: Default::default(),
            content: finger.to_string(),
        }),
        Technical::StringNumber(_) if tabbed => return None,
        Technical::StringNumber(string) => T::StringNumber(xml::StringNumber {
            attributes: Default::default(),
            content: dt::StringNumber(*string),
        }),
        Technical::Other(text) => T::OtherTechnical(xml::OtherTechnical {
            attributes: Default::default(),
            content: text.clone(),
        }),
    })
}

fn slur_to_xml(
    r#type: dt::StartStopContinue,
    line_type: Option<dt::LineType>,
) -> xml::NotationContentTypes {
    xml::NotationContentTypes::Slur(xml::Slur {
        attributes: xml::SlurAttributes {
            r#type,
            bezier_offset: None,
            bezier_offset2: None,
            bezier_x: None,
            bezier_x2: None,
            bezier_y: None,
            bezier_y2: None,
            color: None,
            dash_length: None,
            default_x: None,
            default_y: None,
            id: None,
            line_type,
            number: Some(dt::NumberLevel(1)),
            orientation: None,
            placement: None,
            relative_x: None,
            relative_y: None,
            space_length: None,
        },
        content: (),
    })
}

fn glissando_to_xml(r#type: dt::StartStop, wavy: bool) -> xml::NotationContentTypes {
    xml::NotationContentTypes::Glissando(xml::Glissando {
        attributes: xml::GlissandoAttributes {
            r#type,
            color: None,
            dash_length: None,
            default_x: None,
            default_y: None,
            font_family: None,
            font_size: None,
            font_style: None,
            font_weight: None,
            id: None,
            line_type: Some(if wavy {
                dt::LineType::Wavy
            } else {
                dt::LineType::Solid
            }),
            number: Some(dt::NumberLevel(1)),
            relative_x: None,
            relative_y: None,
            space_length: None,
        },
        content: String::new(),
    })
}

/// A syllable as a `<lyric>` numbered by its verse. A verse label ("1.")
/// has no place.
fn lyric_to_xml(lyric: &Lyric, losses: &mut LossReport) -> xml::Lyric {
    if lyric.label.is_some() {
        losses.note("verse labels");
    }
    xml::Lyric {
        attributes: xml::LyricAttributes {
            number: Some(dt::NmToken(lyric.verse.to_string())),
            ..Default::default()
        },
        content: xml::LyricContents::Text(xml::TextLyric {
            syllabic: Some(xml::Syllabic {
                attributes: (),
                content: match lyric.syllabic {
                    Syllabic::Single => dt::Syllabic::Single,
                    Syllabic::Begin => dt::Syllabic::Begin,
                    Syllabic::Middle => dt::Syllabic::Middle,
                    Syllabic::End => dt::Syllabic::End,
                },
            }),
            text: xml::Text {
                attributes: Default::default(),
                content: lyric.text.clone(),
            },
            extend: lyric.extend.then(|| xml::Extend {
                attributes: Default::default(),
                content: (),
            }),
            ..Default::default()
        }),
    }
}

/// `note`'s beam (as the primary beam; an unbeamed note has none) and stem
/// direction.
fn set_beam_and_stem(content: &mut xml::NoteContents, note: &Note) {
    let beam = match note.beam {
        Some(Beam::Begin) => Some(dt::BeamValue::Begin),
        Some(Beam::Continue) => Some(dt::BeamValue::Continue),
        Some(Beam::End) => Some(dt::BeamValue::End),
        Some(Beam::Unbeamed) | None => None,
    };
    content.beam = beam
        .map(|value| xml::Beam {
            attributes: xml::BeamAttributes {
                number: Some(dt::BeamLevel(1)),
                ..Default::default()
            },
            content: value,
        })
        .into_iter()
        .collect();
    content.stem = note.stem.map(|stem| xml::Stem {
        attributes: xml::StemAttributes::default(),
        content: match stem {
            Stem::Up => dt::StemValue::Up,
            Stem::Down => dt::StemValue::Down,
        },
    });
}

fn build_rest(rest: &Rest, voice_number: u8) -> xml::Note {
    let mut note = build_plain_rest(rest, voice_number);
    if rest.cue {
        // A rest has no ties to lose.
        make_cue(&mut note.content, &mut LossReport::new());
    }
    note
}

fn build_plain_rest(rest: &Rest, voice_number: u8) -> xml::Note {
    let audible = xml::AudibleType::Rest(xml::Rest {
        attributes: xml::RestAttributes::default(),
        content: xml::RestContents {
            display_step: None,
            display_octave: None,
        },
    });
    build_normal_note(
        audible,
        &rest.duration,
        Vec::new(),
        false,
        voice_number,
        rest.fermata,
        &rest.articulations,
        &[],
    )
}

#[allow(clippy::too_many_arguments)]
fn build_normal_note(
    audible: xml::AudibleType,
    duration: &Duration,
    tie: Vec<xml::Tie>,
    is_chord: bool,
    voice_number: u8,
    fermata: bool,
    articulations: &[Articulation],
    ornaments: &[Ornament],
) -> xml::Note {
    let info = xml::NoteType::Normal(xml::NormalInfo {
        chord: is_chord.then_some(xml::Chord {
            attributes: (),
            content: (),
        }),
        audible,
        duration: xml::Duration {
            attributes: (),
            content: dt::PositiveDivisions(sounding_divisions(duration)),
        },
        tie,
    });

    let mut content = empty_note_contents(info);
    content.voice = Some(xml::Voice {
        attributes: (),
        content: voice_number.to_string(),
    });
    content.r#type = Some(xml::Type {
        attributes: xml::TypeAttributes::default(),
        content: to_note_type_value(duration.base),
    });
    content.dot = (0..duration.dots)
        .map(|_| xml::Dot {
            attributes: xml::DotAttributes::default(),
            content: (),
        })
        .collect();
    content.notations = build_notations(fermata, articulations, ornaments);
    if let Some(tuplet) = duration.tuplet {
        content.time_modification = Some(xml::TimeModification {
            attributes: (),
            content: xml::TimeModificationContents {
                actual_notes: xml::ActualNotes {
                    attributes: (),
                    content: dt::NonNegativeInteger(tuplet.actual as u32),
                },
                normal_notes: xml::NormalNotes {
                    attributes: (),
                    content: dt::NonNegativeInteger(tuplet.normal as u32),
                },
                normal_type: None,
                normal_dot: Vec::new(),
            },
        });
    }

    xml::Note {
        attributes: xml::NoteAttributes::default(),
        content,
    }
}

/// Grace notes have no `<duration>` element at all (matching the spec -
/// they borrow time visually rather than occupying real, measured time).
fn build_grace_note(
    note: &Note,
    is_chord: bool,
    voice_number: u8,
    tie: Vec<xml::Tie>,
) -> xml::Note {
    let info = xml::NoteType::Grace(xml::GraceInfo {
        grace: xml::Grace {
            attributes: xml::GraceAttributes::default(),
            content: (),
        },
        info: xml::GraceType::Normal(xml::GraceNormalInfo {
            chord: is_chord.then_some(xml::Chord {
                attributes: (),
                content: (),
            }),
            audible: xml::AudibleType::Pitch(xml_pitch(&note.pitch)),
            tie,
        }),
    });

    let mut content = empty_note_contents(info);
    content.voice = Some(xml::Voice {
        attributes: (),
        content: voice_number.to_string(),
    });
    content.r#type = Some(xml::Type {
        attributes: xml::TypeAttributes::default(),
        content: to_note_type_value(note.duration.base),
    });
    content.dot = (0..note.duration.dots)
        .map(|_| xml::Dot {
            attributes: xml::DotAttributes::default(),
            content: (),
        })
        .collect();
    content.notations = build_notations(note.fermata, &note.articulations, &note.ornaments);
    xml::Note {
        attributes: xml::NoteAttributes::default(),
        content,
    }
}

fn build_notations(
    fermata: bool,
    articulations: &[Articulation],
    ornaments: &[Ornament],
) -> Vec<xml::Notations> {
    let mut items = Vec::new();
    let articulation_types: Vec<xml::ArticulationsType> = articulations
        .iter()
        .filter_map(articulation_to_xml)
        .collect();
    if !articulation_types.is_empty() {
        items.push(xml::NotationContentTypes::Articulations(
            xml::Articulations {
                attributes: xml::ArticulationsAttributes::default(),
                content: articulation_types,
            },
        ));
    }
    let ornament_types = ornaments_to_xml(ornaments);
    if !ornament_types.is_empty() {
        items.push(xml::NotationContentTypes::Ornaments(xml::Ornaments {
            attributes: xml::OrnamentsAttributes::default(),
            content: xml::OrnamentContents {
                ornaments: ornament_types,
                accidental_mark: Vec::new(),
            },
        }));
    }
    if fermata {
        items.push(xml::NotationContentTypes::Fermata(xml::Fermata {
            attributes: xml::FermataAttributes::default(),
            content: dt::FermataShape::Normal,
        }));
    }
    if items.is_empty() {
        Vec::new()
    } else {
        vec![xml::Notations {
            attributes: xml::NotationsAttributes::default(),
            content: xml::NotationsContents {
                footnote: None,
                level: None,
                notations: items,
            },
        }]
    }
}

fn articulation_to_xml(articulation: &Articulation) -> Option<xml::ArticulationsType> {
    use xml::ArticulationsType as T;
    Some(match articulation {
        Articulation::Accent => T::Accent(xml::Accent {
            attributes: Default::default(),
            content: (),
        }),
        Articulation::StrongAccent => T::StrongAccent(xml::StrongAccent {
            attributes: Default::default(),
            content: (),
        }),
        Articulation::Staccato => T::Staccato(xml::Staccato {
            attributes: Default::default(),
            content: (),
        }),
        Articulation::Tenuto => T::Tenuto(xml::Tenuto {
            attributes: Default::default(),
            content: (),
        }),
        Articulation::DetachedLegato => T::DetachedLegato(xml::DetachedLegato {
            attributes: Default::default(),
            content: (),
        }),
        Articulation::Staccatissimo => T::Staccatissimo(xml::Staccatissimo {
            attributes: Default::default(),
            content: (),
        }),
        Articulation::Spiccato => T::Spiccato(xml::Spiccato {
            attributes: Default::default(),
            content: (),
        }),
        Articulation::Scoop => T::Scoop(xml::Scoop {
            attributes: Default::default(),
            content: (),
        }),
        Articulation::Plop => T::Plop(xml::Plop {
            attributes: Default::default(),
            content: (),
        }),
        Articulation::Doit => T::Doit(xml::Doit {
            attributes: Default::default(),
            content: (),
        }),
        Articulation::Falloff => T::Falloff(xml::Falloff {
            attributes: Default::default(),
            content: (),
        }),
        Articulation::Stress => T::Stress(xml::Stress {
            attributes: Default::default(),
            content: (),
        }),
        Articulation::Unstress => T::Unstress(xml::Unstress {
            attributes: Default::default(),
            content: (),
        }),
        Articulation::SoftAccent => T::SoftAccent(xml::SoftAccent {
            attributes: Default::default(),
            content: (),
        }),
        // The model doesn't track the mark's shape - use the default glyph.
        Articulation::BreathMark => T::BreathMark(xml::BreathMark {
            attributes: Default::default(),
            content: dt::BreathMarkValue::Comma,
        }),
        Articulation::Caesura => T::Caesura(xml::Caesura {
            attributes: Default::default(),
            content: dt::CaesuraValue::Normal,
        }),
        Articulation::Other(s) => T::OtherArticulation(xml::OtherArticulation {
            attributes: Default::default(),
            content: s.clone(),
        }),
    })
}

/// The model only marks which note a trill line starts on, not how far it
/// extends, so a `WavyLine` is written as a line starting and stopping on
/// that same note.
fn ornaments_to_xml(ornaments: &[Ornament]) -> Vec<xml::OrnamentType> {
    let mut out = Vec::new();
    for ornament in ornaments {
        if *ornament == Ornament::WavyLine {
            for r#type in [dt::StartStopContinue::Start, dt::StartStopContinue::Stop] {
                out.push(xml::OrnamentType::WavyLine(wavy_line(r#type)));
            }
        } else if let Some(t) = ornament_to_xml(ornament) {
            out.push(t);
        }
    }
    out
}

fn wavy_line(r#type: dt::StartStopContinue) -> xml::WavyLine {
    xml::WavyLine {
        attributes: xml::WavyLineAttributes {
            r#type,
            acclerate: None,
            beats: None,
            color: None,
            default_x: None,
            default_y: None,
            last_beat: None,
            number: None,
            placement: None,
            relative_x: None,
            relative_y: None,
            second_beat: None,
            smufl: None,
            start_note: None,
            trill_step: None,
            two_note_turn: None,
        },
        content: (),
    }
}

fn ornament_to_xml(ornament: &Ornament) -> Option<xml::OrnamentType> {
    use xml::OrnamentType as T;
    Some(match ornament {
        // Two-note tremolos aren't written (reported lost).
        Ornament::TremoloPair(_) => return None,
        Ornament::TrillMark => T::TrillMark(xml::TrillMark {
            attributes: Default::default(),
            content: (),
        }),
        Ornament::Turn => T::Turn(xml::Turn {
            attributes: Default::default(),
            content: (),
        }),
        Ornament::DelayedTurn => T::DelayedTurn(xml::DelayedTurn {
            attributes: Default::default(),
            content: (),
        }),
        Ornament::InvertedTurn => T::InvertedTurn(xml::InvertedTurn {
            attributes: Default::default(),
            content: (),
        }),
        Ornament::DelayedInvertedTurn => T::DelayedInvertedTurn(xml::DelayedInvertedTurn {
            attributes: Default::default(),
            content: (),
        }),
        Ornament::VerticalTurn => T::VerticalTurn(xml::VerticalTurn {
            attributes: Default::default(),
            content: (),
        }),
        Ornament::InvertedVerticalTurn => T::InvertedVerticalTurn(xml::InvertedVerticalTurn {
            attributes: Default::default(),
            content: (),
        }),
        Ornament::Shake => T::Shake(xml::Shake {
            attributes: Default::default(),
            content: (),
        }),
        Ornament::Mordent => T::Mordent(xml::Mordent {
            attributes: Default::default(),
            content: (),
        }),
        Ornament::InvertedMordent => T::InvertedMordent(xml::InvertedMordent {
            attributes: Default::default(),
            content: (),
        }),
        Ornament::Schleifer => T::Schleifer(xml::Schleifer {
            attributes: Default::default(),
            content: (),
        }),
        Ornament::Haydn => T::Haydn(xml::Haydn {
            attributes: Default::default(),
            content: (),
        }),
        // A single-note tremolo (the model has no two-note start/stop form).
        Ornament::Tremolo(marks) => T::Tremolo(xml::Tremolo {
            attributes: xml::TremoloAttributes {
                r#type: Some(dt::TremoloType::Single),
                ..Default::default()
            },
            content: dt::TremoloMarks((*marks).min(8)),
        }),
        // Handled by `ornaments_to_xml`, which needs to emit two elements.
        Ornament::WavyLine => return None,
        Ornament::Other(s) => T::OtherOrnament(xml::OtherOrnament {
            attributes: Default::default(),
            content: s.clone(),
        }),
    })
}

fn dynamic_to_xml(dynamic: &Dynamic) -> Option<xml::DynamicsType> {
    use xml::DynamicsType as T;
    Some(match dynamic {
        Dynamic::P => T::P(xml::P {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::Pp => T::Pp(xml::Pp {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::Ppp => T::Ppp(xml::Ppp {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::Pppp => T::Pppp(xml::Pppp {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::Ppppp => T::Ppppp(xml::Ppppp {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::Pppppp => T::Pppppp(xml::Pppppp {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::F => T::F(xml::F {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::Ff => T::Ff(xml::Ff {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::Fff => T::Fff(xml::Fff {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::Ffff => T::Ffff(xml::Ffff {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::Fffff => T::Fffff(xml::Fffff {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::Ffffff => T::Ffffff(xml::Ffffff {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::Mp => T::Mp(xml::Mp {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::Mf => T::Mf(xml::Mf {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::Sf => T::Sf(xml::Sf {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::Sfp => T::Sfp(xml::Sfp {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::Sfpp => T::Sfpp(xml::Sfpp {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::Fp => T::Fp(xml::Fp {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::Rf => T::Rf(xml::Rf {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::Rfz => T::Rfz(xml::Rfz {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::Sfz => T::Sfz(xml::Sfz {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::Sffz => T::Sffz(xml::Sffz {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::Fz => T::Fz(xml::Fz {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::N => T::N(xml::N {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::Pf => T::Pf(xml::Pf {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::Sfzp => T::Sfzp(xml::Sfzp {
            attributes: Default::default(),
            content: (),
        }),
        Dynamic::Other(s) => T::OtherDynamics(xml::OtherDynamics {
            attributes: Default::default(),
            content: s.clone(),
        }),
    })
}

fn wedge_to_xml(wedge: Wedge) -> xml::Wedge {
    let r#type = match wedge {
        Wedge::CrescendoStart => dt::WedgeType::Crescendo,
        Wedge::DiminuendoStart => dt::WedgeType::Diminuendo,
        Wedge::Stop => dt::WedgeType::Stop,
    };
    xml::Wedge {
        attributes: xml::WedgeAttributes {
            r#type,
            color: None,
            dash_length: None,
            default_x: None,
            default_y: None,
            id: None,
            line_type: None,
            niente: None,
            number: None,
            relative_x: None,
            relative_y: None,
            space_length: None,
            spread: None,
        },
        content: (),
    }
}

fn empty_note_contents(info: xml::NoteType) -> xml::NoteContents {
    xml::NoteContents {
        info,
        instrument: Vec::new(),
        footnote: None,
        level: None,
        voice: None,
        r#type: None,
        dot: Vec::new(),
        accidental: None,
        time_modification: None,
        stem: None,
        notehead: None,
        notehead_text: None,
        staff: None,
        beam: Vec::new(),
        notations: Vec::new(),
        lyric: Vec::new(),
        play: None,
        listen: None,
    }
}

fn xml_pitch(pitch: &scores_core::Pitch) -> xml::Pitch {
    xml::Pitch {
        attributes: (),
        content: xml::PitchContents {
            step: xml::Step {
                attributes: (),
                content: to_xml_step(pitch.step),
            },
            alter: (pitch.alter != 0).then_some(xml::Alter {
                attributes: (),
                content: dt::Semitones(pitch.alter as i16),
            }),
            octave: xml::Octave {
                attributes: (),
                content: dt::Octave(pitch.octave.clamp(0, 9) as u8),
            },
        },
    }
}

fn xml_ties(tie: Tie) -> Vec<xml::Tie> {
    let make = |t: dt::StartStop| xml::Tie {
        attributes: xml::TieAttributes {
            r#type: t,
            time_only: None,
        },
        content: (),
    };
    match tie {
        Tie::None => vec![],
        Tie::Start => vec![make(dt::StartStop::Start)],
        Tie::Stop => vec![make(dt::StartStop::Stop)],
        Tie::StartStop => vec![make(dt::StartStop::Stop), make(dt::StartStop::Start)],
    }
}

/// The note/rest's own written length (base value + dots, ignoring any
/// tuplet ratio - that is instead conveyed by `<time-modification>`), in
/// integer `<duration>` divisions.
fn sounding_divisions(duration: &Duration) -> u32 {
    (duration.quarter_length() * DIVISIONS as f64)
        .round()
        .max(1.0) as u32
}

fn to_note_type_value(base: NoteValue) -> dt::NoteTypeValue {
    match base {
        NoteValue::Maxima => dt::NoteTypeValue::Maxima,
        NoteValue::Long => dt::NoteTypeValue::Long,
        NoteValue::Breve => dt::NoteTypeValue::Breve,
        NoteValue::Whole => dt::NoteTypeValue::Whole,
        NoteValue::Half => dt::NoteTypeValue::Half,
        NoteValue::Quarter => dt::NoteTypeValue::Quarter,
        NoteValue::Eighth => dt::NoteTypeValue::Eighth,
        NoteValue::Sixteenth => dt::NoteTypeValue::Sixteenth,
        NoteValue::ThirtySecond => dt::NoteTypeValue::ThirtySecond,
        NoteValue::SixtyFourth => dt::NoteTypeValue::SixtyFourth,
        NoteValue::OneHundredTwentyEighth => dt::NoteTypeValue::OneHundredTwentyEighth,
        NoteValue::TwoHundredFiftySixth => dt::NoteTypeValue::TwoHundredFiftySixth,
    }
}

fn to_xml_step(step: Step) -> dt::Step {
    match step {
        Step::A => dt::Step::A,
        Step::B => dt::Step::B,
        Step::C => dt::Step::C,
        Step::D => dt::Step::D,
        Step::E => dt::Step::E,
        Step::F => dt::Step::F,
        Step::G => dt::Step::G,
    }
}

fn to_xml_mode(mode: Mode) -> dt::Mode {
    match mode {
        Mode::Major => dt::Mode::Major,
        Mode::Minor => dt::Mode::Minor,
        Mode::Ionian => dt::Mode::Ionian,
        Mode::Dorian => dt::Mode::Dorian,
        Mode::Phrygian => dt::Mode::Phrygian,
        Mode::Lydian => dt::Mode::Lydian,
        Mode::Mixolydian => dt::Mode::Mixolydian,
        Mode::Aeolian => dt::Mode::Aeolian,
        Mode::Locrian => dt::Mode::Locrian,
    }
}
