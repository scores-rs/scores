//! Builds a `guitarpro::model::optimized::LoadedScore` from a [`Score`] and
//! serializes it to an `.mscz` archive via `guitarpro::write_mscz`. See the
//! module docs in [`crate`] for what actually survives the round trip.

use crate::convert::{
    articulation_to_optimized, barline_to_optimized, chord_symbol_to_optimized, clef_to_optimized,
    duration_to_optimized, dynamic_to_optimized, fingering_to_optimized,
    key_signature_to_optimized, navigation_to_optimized, notehead_to_optimized,
    ornament_to_optimized, pitch_to_optimized, slur_to_optimized, transposition_to_optimized,
    wedge_to_optimized,
};
use guitarpro::model::optimized::LoadedScore;
use guitarpro::model::optimized::beat::{Beat as OptBeat, GraceNote, StaffText, Voice as OptVoice};
use guitarpro::model::optimized::effect::{BeatEvent, HairpinEvent, HairpinKind};
use guitarpro::model::optimized::global::{
    Instrument, InstrumentId, InstrumentKind, SCORE_FORMAT_VERSION, Score as OptScore, StaffId,
    TrackId,
};
use guitarpro::model::optimized::metadata::{Metadata, TimeSignature as OptTimeSignature};
use guitarpro::model::optimized::note::{
    Articulation as OptArticulation, Note as OptNote, TieType,
};
use guitarpro::model::optimized::timeline::{
    Barline as OptBarline, BarlineStyle, Ending as OptEnding, EndingKind, JumpKind, MeasureDef,
    NavigationEvent,
};
use guitarpro::model::optimized::track::{MeasureData, StaffDef, StaffDisplay, Track};
use guitarpro::{MsczArchive, MsczEntry, MsczFile};
use scores_core::{BarlineType, CreditKind, Feature, NoteValue, is_classic_clef, report_unwritten};
use scores_core::{
    Clef, Direction, Duration, Event, KeySignature, LossReport, Measure, Note, Ornament, Part,
    Placement, Rest, Result, Score, ScoresError, Tie, TimeSignature, Transposition, Tuplet, Wedge,
};
use std::collections::{BTreeMap, HashMap, VecDeque};

const TICK_RESOLUTION: u16 = 960;
const MSCX_PATH: &str = "score.mscx";

pub fn write(score: &Score, losses: &mut LossReport) -> Result<Vec<u8>> {
    // Track which original parts are multi-staff before splitting.
    let staff_groups = multi_staff_groups(score);

    for part in score.parts.iter().filter(|p| p.is_multi_staff()) {
        let cross = part
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.events)
            .flat_map(Event::notes)
            .filter(|n| n.staff.is_some())
            .count();
        if cross > 0 {
            losses.note_n("cross-staff notes", cross);
        }
    }

    let score = score.with_single_staff_parts();
    let score: &Score = &score;
    if score.parts.is_empty() {
        return Err(ScoresError::Unsupported(
            "cannot write an empty score to MuseScore format".into(),
        ));
    }

    report_unwritten(
        score,
        |feature| match feature {
            Feature::Clef(clef) => is_classic_clef(clef) || clef == Clef::Tab,
            Feature::NoteValue(value) => value == NoteValue::OneHundredTwentyEighth,
            Feature::Barline(kind) => kind != BarlineType::LightHeavyLight,
            Feature::GraceSlash => true,
            Feature::ChurchMode(_)
            | Feature::TimeSymbol(_)
            | Feature::CompositeMeter { .. }
            | Feature::Cue
            | Feature::SlurStyle
            | Feature::ClefChange => false,
            Feature::Credit(CreditKind::Copyright)
            | Feature::Credit(CreditKind::Lyricist)
            | Feature::ShortName => true,
            Feature::Direction => true,
            Feature::RehearsalMark => true,
            Feature::Lyric | Feature::Credit(_) => false,
            // Stopped marks (with open strings) are reported on their own.
            Feature::Technical(
                scores_core::TechnicalKind::Bowing
                | scores_core::TechnicalKind::Fingering
                | scores_core::TechnicalKind::StringNumber
                | scores_core::TechnicalKind::OpenOrStopped,
            ) => true,
            Feature::Spanner(scores_core::SpannerType::Glissando)
            | Feature::Spanner(scores_core::SpannerType::Line) => true,
            Feature::Technical(_)
            | Feature::Arpeggio
            | Feature::Spanner(_)
            | Feature::TremoloPair => false,
            // A capo is reported on its own.
            Feature::Tuning | Feature::TabPosition => true,
            Feature::Piece => false,
        },
        losses,
    );
    let loaded = build_loaded_score(score, losses);
    let mscx = guitarpro::convert::mscz::loaded_score_to_mscx(&loaded);
    let raw_xml = merge_grand_staff_parts(mscx.raw_xml, &staff_groups);

    let container_xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<container>\n  <rootfiles>\n    <rootfile full-path=\"{MSCX_PATH}\"/>\n  </rootfiles>\n</container>\n"
    );
    let archive = MsczArchive {
        rootfiles: vec![MSCX_PATH.to_string()],
        entries: vec![
            MsczEntry {
                path: "META-INF/container.xml".to_string(),
                data: container_xml.into_bytes(),
            },
            MsczEntry {
                path: MSCX_PATH.to_string(),
                data: raw_xml.clone().into_bytes(),
            },
        ],
    };
    let file = MsczFile {
        archive,
        mscx: guitarpro::model::mscz::Mscx { raw_xml, ..mscx },
    };

    guitarpro::write_mscz(&file)
        .map_err(|e| ScoresError::Write(format!("failed to serialize MuseScore file: {e}")))
}

fn build_loaded_score(score: &Score, losses: &mut LossReport) -> LoadedScore {
    let measure_count = score
        .parts
        .iter()
        .map(|p| p.measures.len())
        .max()
        .unwrap_or(0);
    let rehearsal_marks: Vec<_> = (0..measure_count)
        .map(|index| RehearsalMark::of(score, index))
        .collect();
    note_shared_losses(score, measure_count, &rehearsal_marks, losses);
    // A drum set plays a drum kit, whatever its program.
    let drum_programs = score
        .parts
        .iter()
        .filter(|p| is_drum_part(p) && p.instrument.midi_program.is_some());
    losses.note_n("MIDI programs of drum parts", drum_programs.count());
    losses.note_n("capos", score.parts.iter().filter(|p| p.capo > 0).count());
    losses.note_n(
        "string tunings of drum parts",
        score
            .parts
            .iter()
            .filter(|p| is_drum_part(p) && !p.tuning.is_empty())
            .count(),
    );

    let instruments: Vec<Instrument> = score
        .parts
        .iter()
        .map(|part| Instrument {
            name: part.name.clone().unwrap_or_else(|| part.id.clone()),
            abbreviation: part.short_name.clone(),
            instrument_sound: None,
            midi_channel: 0,
            midi_port: 0,
            midi_program: part.instrument.midi_program.unwrap_or(0),
            midi_bank: None,
            volume: None,
            pan: None,
            // A part in a percussion clef is a drum set, on a percussion
            // staff whose notes are drum-map (General MIDI) pitches.
            kind: if is_drum_part(part) {
                InstrumentKind::Percussion
            } else if !part.tuning.is_empty() {
                // MuseScore lists strings lowest first.
                InstrumentKind::Stringed {
                    tuning: part
                        .tuning
                        .iter()
                        .rev()
                        .map(|&p| pitch_to_optimized(p))
                        .collect(),
                    string_count: part.tuning.len().min(u8::MAX as usize) as u8,
                    capo: part.capo,
                }
            } else {
                InstrumentKind::Pitched
            },
            transpose: transposition_to_optimized(part.instrument.transposition),
            gp_strings: Vec::new(),
        })
        .collect();

    let staves: Vec<StaffDef> = score
        .parts
        .iter()
        .map(|part| {
            let clef = part
                .measures
                .first()
                .and_then(|m| m.attributes.clef)
                .unwrap_or_default();
            StaffDef {
                clef: clef_to_optimized(clef),
                display: if clef == Clef::Tab {
                    StaffDisplay::Tab
                } else {
                    StaffDisplay::Notation
                },
            }
        })
        .collect();

    let tracks: Vec<Track> = score
        .parts
        .iter()
        .enumerate()
        .map(|(index, part)| {
            build_track(score, part, index, measure_count, &rehearsal_marks, losses)
        })
        .collect();

    let mut time_sig = TimeSignature::default();
    let mut timeline: Vec<MeasureDef> = (0..measure_count)
        .map(|index| {
            let def = build_measure_def(score, index, time_sig);
            if let Some(ts) = def.time_signature {
                time_sig = TimeSignature::new(ts.numerator, ts.denominator);
            }
            def
        })
        .collect();
    add_endings(score, &mut timeline);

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
    let master_tempo = first_attrs.and_then(|a| a.tempo).unwrap_or_default().bpm;

    let metadata = Metadata {
        work: None,
        movement_number: None,
        title: score.title.clone().unwrap_or_default(),
        artist: None,
        album: None,
        composer: score.composer.clone(),
        lyricist: score.credits.lyricist.clone(),
        year: None,
        copyright: score.credits.copyright.clone(),
        identification: None,
        credits: Vec::new(),
        master_tempo,
        time_signature: OptTimeSignature {
            numerator: time_signature.beats,
            denominator: time_signature.beat_type,
        },
        key_signature: key_signature_to_optimized(key_signature),
        chords: Vec::new(),
        scale_hint: None,
    };

    LoadedScore {
        score: OptScore {
            format_version: SCORE_FORMAT_VERSION,
            metadata,
            instruments,
            staves,
            tracks,
            groups: Vec::new(),
            timeline,
            lyric_lines: Vec::new(),
            lyric_projections: Vec::new(),
            defaults: None,
        },
        layout: None,
    }
}

/// Time and key signatures, tempo, repeats, endings and jumps are
/// system-wide in MuseScore, written from the first part with each
/// measure: what another part sets differently is lost.
fn note_shared_losses(
    score: &Score,
    measure_count: usize,
    rehearsal_marks: &[Option<RehearsalMark<'_>>],
    losses: &mut LossReport,
) {
    let mut time_signature = TimeSignature::default();
    let mut concert_key = KeySignature::default();
    let mut tempo = scores_core::Tempo::default().bpm;
    for index in 0..measure_count {
        let mut parts = score.parts.iter().filter(|p| p.measures.len() > index);
        let Some(first) = parts.next() else {
            continue;
        };
        let shared = &first.measures[index];
        let sounding = |part: &Part, key| part.instrument.transposition.sounding_key(key);
        time_signature = shared.attributes.time_signature.unwrap_or(time_signature);
        if let Some(key) = shared.attributes.key_signature {
            concert_key = sounding(first, key);
        }
        tempo = shared.attributes.tempo.map_or(tempo, |t| t.bpm);
        let shared_mark = rehearsal_marks[index].as_ref().map(|mark| mark.label);
        for part in parts {
            let measure = &part.measures[index];
            let attributes = &measure.attributes;
            if attributes
                .time_signature
                .is_some_and(|t| t != time_signature)
            {
                losses.note("time signature changes differing between parts");
            }
            if attributes
                .key_signature
                .is_some_and(|k| sounding(part, k) != concert_key)
            {
                losses.note("key changes differing between parts");
            }
            if attributes.tempo.is_some_and(|t| t.bpm != tempo) {
                losses.note("tempo changes differing between parts");
            }
            if measure.barline.repeat_start != shared.barline.repeat_start
                || measure.barline.repeat_end != shared.barline.repeat_end
            {
                losses.note("repeats differing between parts");
            }
            if measure.barline.ending != shared.barline.ending {
                losses.note("endings differing between parts");
            }
            if measure.navigation != shared.navigation {
                losses.note("navigation marks differing between parts");
            }
            if measure
                .rehearsal_mark
                .as_ref()
                .is_some_and(|mark| Some(mark) != shared_mark)
            {
                losses.note("rehearsal marks differing between parts");
            }
        }
    }
}

fn build_track(
    score: &Score,
    part: &Part,
    index: usize,
    measure_count: usize,
    rehearsal_marks: &[Option<RehearsalMark<'_>>],
    losses: &mut LossReport,
) -> Track {
    let track_id = TrackId(index as u8);
    let mut measures: BTreeMap<_, _> = BTreeMap::new();
    let mut hairpins = HairpinIds::default();
    let mut span_lines = SpanLines::default();
    let mut written_key = KeySignature::default();
    let mut time_signature = TimeSignature::default();

    for measure_index in 0..measure_count {
        let Some(measure) = part.measures.get(measure_index) else {
            continue;
        };
        written_key = measure.attributes.key_signature.unwrap_or(written_key);
        time_signature = measure.attributes.time_signature.unwrap_or(time_signature);
        let measure_rest = Rest::new(Duration::from_quarter_length_quantized(
            time_signature.beats as f64 * 4.0 / time_signature.beat_type as f64,
        )); // Spelled to match the sounding key MuseScore will show.
        let interval = part.instrument.transposition.for_written_key(written_key);
        let fretted = !part.tuning.is_empty();
        let idx = guitarpro::model::optimized::global::MeasureIndex(measure_index as u16);

        let mut voices: HashMap<u8, OptVoice> = HashMap::new();
        // Voices of one written number (0 and 1 share one): the first with
        // events is written; an empty one is no loss.
        let mut filled: Vec<u8> = Vec::new();
        for voice in &measure.voices {
            let voice_id = voice.number.saturating_sub(1);
            if filled.contains(&voice_id) {
                if !voice.events.is_empty() {
                    losses.note("extra voices");
                }
                continue;
            }
            if voices.contains_key(&voice_id) && voice.events.is_empty() {
                continue;
            }
            if !voice.events.is_empty() {
                filled.push(voice_id);
            }
            let beats = voice_beats(
                &voice.events,
                voice.number,
                NoteStyle {
                    transposition: interval,
                    fretted,
                },
                &measure_rest,
                &mut hairpins,
                &mut span_lines,
                losses,
            );
            voices.insert(voice_id, OptVoice { voice_id, beats });
        }
        span_lines.finish_measure(measure_index);
        attach_directions(&measure.directions, &mut voices, losses);
        if let Some(mark) = rehearsal_marks.get(measure_index).and_then(Option::as_ref) {
            mark.place(index, &mut voices, losses);
        }
        // The timeline has the shared barline; a part's own replaces it.
        let shared = shared_measure(score, measure_index).map(|m| m.barline.kind);
        let barline_right = (shared != Some(measure.barline.kind)).then(|| OptBarline {
            style: barline_to_optimized(measure.barline.kind),
            ending: None,
        });

        measures.insert(
            idx,
            MeasureData {
                measure_index: idx,
                track_id,
                repeat: None,
                voices,
                barline_right,
                gp_line_break: 0,
                gp_simile_mark: None,
                // The first measure's clef is the staff's own.
                clef: measure
                    .attributes
                    .clef
                    .filter(|_| measure_index > 0)
                    .map(clef_to_optimized),
            },
        );
    }

    span_lines.pair(&mut measures, losses);
    // A hairpin's stop must be in its voice; a line's may be in any.
    let trailing_stops: Vec<_> = hairpins
        .close_all()
        .into_iter()
        .map(|(voice, stop)| (voice, false, stop))
        .chain(
            span_lines
                .close_all()
                .into_iter()
                .map(|(voice, stop)| (voice, true, stop)),
        )
        .collect();
    if !trailing_stops.is_empty() {
        let closed = trailing_stops.len();
        let mut unplaced = 0usize;
        if let Some(last_measure) = measures.values_mut().last() {
            for (voice_id, any_voice, stop) in trailing_stops {
                let fallback = last_measure
                    .voices
                    .values()
                    .filter(|v| any_voice && !v.beats.is_empty())
                    .map(|v| v.voice_id)
                    .min();
                let target = Some(voice_id)
                    .filter(|id| {
                        last_measure
                            .voices
                            .get(id)
                            .is_some_and(|v| !v.beats.is_empty())
                    })
                    .or(fallback);
                match target.and_then(|id| last_measure.voices.get_mut(&id)?.beats.last_mut()) {
                    Some(last_beat) => last_beat.events.push(stop),
                    None => unplaced += 1,
                }
            }
        } else {
            unplaced = trailing_stops.len();
        }
        losses.note_n("spans without an end", unplaced);
        losses.note_n(
            "spans without an end, closed at the part's end",
            closed - unplaced,
        );
    }

    Track {
        id: track_id,
        name: part.name.clone().unwrap_or_else(|| part.id.clone()),
        instrument: InstrumentId(index as u8),
        staves: vec![StaffId(index as u8)],
        measures,
        gp_diagrams: Vec::new(),
    }
}

/// A measure's rehearsal mark. MuseScore's are system text: written once,
/// on the lowest voice with beats of the first part with something in the
/// measure (a voice with events is always written).
struct RehearsalMark<'a> {
    /// The first part's to have one.
    label: &'a String,
    /// The part writing it.
    holder: Option<usize>,
    /// The part reporting it if none can write it: the first with the
    /// measure.
    reporter: Option<usize>,
}

impl<'a> RehearsalMark<'a> {
    fn of(score: &'a Score, index: usize) -> Option<Self> {
        let measures = score.parts.iter().map(|p| p.measures.get(index));
        let label = measures.clone().find_map(|m| m?.rehearsal_mark.as_ref())?;
        Some(Self {
            label,
            holder: measures
                .clone()
                .position(|m| m.is_some_and(|m| m.voices.iter().any(|v| !v.events.is_empty()))),
            reporter: measures.clone().position(|m| m.is_some()),
        })
    }

    /// Puts it on part `part`'s built voices, if it is the holder.
    fn place(&self, part: usize, voices: &mut HashMap<u8, OptVoice>, losses: &mut LossReport) {
        if self.holder != Some(part) {
            if self.holder.is_none() && self.reporter == Some(part) {
                losses.note("rehearsal marks");
            }
            return;
        }
        let voice = voices
            .values_mut()
            .filter(|v| !v.beats.is_empty())
            .min_by_key(|v| v.voice_id);
        match voice {
            Some(voice) => voice.beats[0].events.push(BeatEvent::Rehearsal(
                guitarpro::model::optimized::effect::RehearsalEvent {
                    label: self.label.clone(),
                    enclosure: guitarpro::model::optimized::effect::RehearsalEnclosure::Box,
                },
            )),
            None => losses.note("rehearsal marks"),
        }
    }
}

/// Repeats are shared across the whole system (like tempo/time/key
/// signature), so - matching every other multi-part plugin in this
/// workspace - the first part with a measure at this index wins.
fn shared_measure(score: &Score, index: usize) -> Option<&Measure> {
    score.parts.iter().find_map(|p| p.measures.get(index))
}

fn build_measure_def(score: &Score, index: usize, running_time: TimeSignature) -> MeasureDef {
    let shared = shared_measure(score, index);
    let attrs = shared.map(|m| &m.attributes);
    let barline = shared.map(|m| &m.barline);
    let idx = guitarpro::model::optimized::global::MeasureIndex(index as u16);

    let mut navigation = Vec::new();
    if barline.is_some_and(|b| b.repeat_start) {
        navigation.push(NavigationEvent {
            measure_index: idx,
            kind: JumpKind::RepeatOpen,
            repeat_count: None,
        });
    }
    if let Some(times) = barline.and_then(|b| b.repeat_end) {
        navigation.push(NavigationEvent {
            measure_index: idx,
            kind: JumpKind::RepeatClose,
            repeat_count: Some(times.min(u8::MAX as u32) as u8),
        });
    }
    for &mark in shared.map(|m| m.navigation.as_slice()).unwrap_or_default() {
        navigation.push(NavigationEvent {
            measure_index: idx,
            kind: navigation_to_optimized(mark),
            repeat_count: None,
        });
    }

    let time_signature = attrs.and_then(|a| a.time_signature);
    let effective = time_signature.unwrap_or(running_time);
    let duration_ticks =
        (effective.beats as u32) * (TICK_RESOLUTION as u32 * 4 / effective.beat_type.max(1) as u32);

    MeasureDef {
        index: idx,
        tempo: attrs.and_then(|a| a.tempo).map(|t| t.bpm),
        time_signature: time_signature.map(|ts| OptTimeSignature {
            numerator: ts.beats,
            denominator: ts.beat_type,
        }),
        // The timeline's key is the concert one; `guitarpro` derives a
        // transposing staff's written key from it.
        key_signature: attrs
            .and_then(|a| a.key_signature)
            .map(|key| concert_key(score, index, key))
            .map(key_signature_to_optimized),
        marker: None,
        navigation,
        tick_resolution: TICK_RESOLUTION,
        duration_ticks,
        barline_left: None,
        barline_right: barline
            .map(|b| barline_to_optimized(b.kind))
            .filter(|&style| style != BarlineStyle::Regular)
            .map(|style| OptBarline {
                style,
                ending: None,
            }),
        gp_beams: None,
        gp_fermatas: Vec::new(),
        gp_free_time: false,
    }
}

/// `key`, the written key the shared measure `index` sets, as the
/// sounding one.
fn concert_key(score: &Score, index: usize, key: KeySignature) -> KeySignature {
    let transposition = score
        .parts
        .iter()
        .find(|p| p.measures.get(index).is_some())
        .map(|p| p.instrument.transposition)
        .unwrap_or_default();
    transposition.sounding_key(key)
}

/// Endings (system-wide, from the first part with each measure, like
/// repeats): a `Start` on the first measure's left barline, a `Stop`
/// (closed) or `Discontinue` (open) on the last one's right barline.
fn add_endings(score: &Score, timeline: &mut [MeasureDef]) {
    for index in 0..timeline.len() {
        let Some(ending) = shared_measure(score, index).and_then(|m| m.barline.ending.as_ref())
        else {
            continue;
        };
        let end = (index + ending.measures.max(1) as usize - 1).min(timeline.len() - 1);
        let opt_ending = |kind| OptEnding {
            numbers: ending.numbers.clone(),
            text: None,
            kind,
        };
        timeline[index].barline_left = Some(OptBarline {
            style: BarlineStyle::Regular,
            ending: Some(opt_ending(EndingKind::Start)),
        });
        timeline[end]
            .barline_right
            .get_or_insert(OptBarline {
                style: BarlineStyle::Regular,
                ending: None,
            })
            .ending = Some(opt_ending(if ending.closed {
            EndingKind::Stop
        } else {
            EndingKind::Discontinue
        }));
    }
}

/// Hairpin ids for a part: each start pairs with the next stop in its
/// voice; a stop with nothing open is dropped.
#[derive(Default)]
struct HairpinIds {
    open: HashMap<u8, u8>,
    next: u8,
}

impl HairpinIds {
    /// A start or stop. When a new start replaces an open hairpin in the
    /// same voice, the old one is stopped first (two events returned).
    fn event(&mut self, voice: u8, wedge: Wedge, losses: &mut LossReport) -> Vec<BeatEvent> {
        let kind = wedge_to_optimized(wedge);
        if kind == HairpinKind::Stop {
            let Some(id) = self.open.remove(&voice) else {
                losses.note("hairpin ends without a start");
                return Vec::new();
            };
            return vec![BeatEvent::Hairpin(HairpinEvent {
                id,
                kind,
                line: false,
            })];
        }
        let mut events = Vec::new();
        if let Some(old_id) = self.open.remove(&voice) {
            events.push(BeatEvent::Hairpin(HairpinEvent {
                id: old_id,
                kind: HairpinKind::Stop,
                line: false,
            }));
        }
        self.next = self.next.wrapping_add(1).max(1);
        self.open.insert(voice, self.next);
        events.push(BeatEvent::Hairpin(HairpinEvent {
            id: self.next,
            kind,
            line: false,
        }));
        events
    }

    /// Stop events for all hairpins still open at end of track,
    /// keyed by voice id.
    fn close_all(&mut self) -> Vec<(u8, BeatEvent)> {
        self.open
            .drain()
            .map(|(voice, id)| {
                (
                    voice.saturating_sub(1),
                    BeatEvent::Hairpin(HairpinEvent {
                        id,
                        kind: HairpinKind::Stop,
                        line: false,
                    }),
                )
            })
            .collect()
    }
}

/// A line still open in a part.
struct OpenLine {
    /// The voice it starts in.
    voice: u8,
    /// Its writer id; none for a line dropped for want of one, kept open
    /// so its stop ends it quietly.
    id: Option<u8>,
    style: scores_core::LineStyle,
    /// Where it starts: (measure, tick).
    at: (u16, u32),
}

/// A part's lines. While a measure's voices are built (one after another,
/// not in time order) its line starts and stops are written with no id
/// yet, and their marks kept per voice in beat order; [`SpanLines::pair`]
/// then pairs them across the part in time order and gives each line a
/// writer id of its own.
#[derive(Default)]
struct SpanLines {
    /// The measure being built's line marks, per voice id, in beat order.
    marks: HashMap<u8, VecDeque<LineMark>>,
    /// Each built measure's marks.
    measures: HashMap<usize, HashMap<u8, VecDeque<LineMark>>>,
    /// Oldest first.
    open: Vec<OpenLine>,
    /// Closed lines' ids, not reused before the writer ends their line:
    /// at their stop's note's end, (measure, tick).
    closing: Vec<(u8, (u16, u32))>,
    next: u8,
}

/// A line start or stop as built.
#[derive(Clone, Copy)]
struct LineMark {
    edge: scores_core::SpanEdge,
    style: scores_core::LineStyle,
    /// A start with a text the writer drops.
    text: bool,
    /// On a grace note after its beat: at the beat's end.
    after: bool,
    /// A chord's stop beyond its notes' own count: it ends only a line of
    /// its style in its voice, and is dropped quietly if there is none.
    extra: bool,
}

/// A mark found on a built beat, at the tick it is paired at.
#[derive(Clone, Copy)]
struct FoundMark {
    tick: u32,
    /// Its beat's end.
    end: u32,
    voice: u8,
    /// The index of its event among the measure's line events, in voice
    /// and beat order.
    index: usize,
    mark: LineMark,
}

/// What a stop may end.
#[derive(Clone, Copy, PartialEq)]
enum StopMatch {
    /// A line of its style, in its voice first.
    Style,
    /// A line of its style in its voice only.
    OwnVoice,
    /// A line of its style started just now in its voice (a line on one
    /// note).
    JustStarted,
    /// Any line, its style and voice first.
    Any,
}

impl SpanLines {
    /// A line start or stop on a beat of voice `voice` (a voice number).
    fn mark(
        &mut self,
        voice: u8,
        spanner: &scores_core::Spanner,
        extra: bool,
        after: bool,
    ) -> Option<BeatEvent> {
        use guitarpro::model::optimized::effect::{SpanLineEvent, SpanLineKind};
        let scores_core::SpannerKind::Line { style, text } = &spanner.kind else {
            return None;
        };
        let kind = match (spanner.edge, style) {
            (scores_core::SpanEdge::Stop, _) => SpanLineKind::Stop,
            (_, scores_core::LineStyle::Dashed) => SpanLineKind::DashesStart,
            _ => SpanLineKind::BracketStart,
        };
        self.marks
            .entry(voice.saturating_sub(1))
            .or_default()
            .push_back(LineMark {
                edge: spanner.edge,
                style: *style,
                text: text.is_some(),
                extra,
                after,
            });
        Some(BeatEvent::SpanLine(SpanLineEvent { id: 0, kind }))
    }

    /// Done building the measure at `index`.
    fn finish_measure(&mut self, index: usize) {
        let marks = std::mem::take(&mut self.marks);
        if !marks.is_empty() {
            self.measures.insert(index, marks);
        }
    }

    /// Pairs the part's line marks in time order. At one tick, stops end
    /// lines open before it, then lines start; a stop still unmatched then
    /// ends a line of its style its voice just started (so a note's start
    /// and stop of one style read as a line ending where the next starts,
    /// or, alone, as a line on that note, not as the end of another
    /// voice's line). A stop ends the newest open line
    /// (lines mostly nest), preferring its own style, then its own voice;
    /// one finding no line of its style waits for its note's end, where
    /// the writer puts it, before taking one of another style. Lines still
    /// open stay in `open`.
    fn pair(
        &mut self,
        measures: &mut BTreeMap<guitarpro::model::optimized::global::MeasureIndex, MeasureData>,
        losses: &mut LossReport,
    ) {
        use scores_core::SpanEdge;
        for (index, measure) in measures.iter_mut() {
            let Some(mut marks) = self.measures.remove(&usize::from(index.0)) else {
                continue;
            };
            let mut voice_ids: Vec<u8> = measure.voices.keys().copied().collect();
            voice_ids.sort_unstable();
            // The line events in voice and beat order, matched with their
            // marks, which were made in that order.
            let mut found: Vec<FoundMark> = Vec::new();
            let mut events = 0;
            for &voice_id in &voice_ids {
                let mut tick = 0u32;
                let voice_marks = marks.entry(voice_id).or_default();
                for beat in &measure.voices[&voice_id].beats {
                    let end = tick + beat.duration.ticks(u32::from(TICK_RESOLUTION));
                    for event in &beat.events {
                        if !matches!(event, BeatEvent::SpanLine(_)) {
                            continue;
                        }
                        let index = events;
                        events += 1;
                        // One without its mark gets no id: it is dropped.
                        let Some(mark) = voice_marks.pop_front() else {
                            debug_assert!(false, "a line event without its mark");
                            continue;
                        };
                        let at = if mark.after { end } else { tick };
                        found.push(FoundMark {
                            tick: at,
                            end,
                            voice: voice_id,
                            index,
                            mark,
                        });
                    }
                    tick = end;
                }
            }
            // By the tick they're paired at; a waiting stop is queued
            // again at its note's end, flagged.
            let mut queue: BTreeMap<u32, Vec<(FoundMark, bool)>> = BTreeMap::new();
            for f in &found {
                queue.entry(f.tick).or_default().push((*f, false));
            }
            // Line event index → writer id, or none for a dropped mark.
            let mut ids: Vec<Option<u8>> = vec![None; events];
            while let Some((tick, at_tick)) = queue.pop_first() {
                let now = (index.0, tick);
                let stops = at_tick
                    .iter()
                    .filter(|(f, _)| f.mark.edge == SpanEdge::Stop);
                let mut unmatched = Vec::new();
                for &(f, waited) in stops {
                    // A waiting stop is at its note's end, which the writer
                    // reaches before the starts there.
                    let before = waited.then_some(now);
                    // A stop whose voice starts a line of its style now
                    // ends no other voice's line: if none of its own is
                    // open, it ends the one starting (a line on one note).
                    let convert = |s| match s {
                        scores_core::LineStyle::Dotted => scores_core::LineStyle::Solid,
                        other => other,
                    };
                    let starts_own = at_tick.iter().any(|(g, _)| {
                        g.mark.edge == SpanEdge::Start
                            && g.voice == f.voice
                            && convert(g.mark.style) == convert(f.mark.style)
                    });
                    let rule = if !waited && starts_own {
                        StopMatch::OwnVoice
                    } else {
                        StopMatch::Style
                    };
                    match self.close(&f, rule, before, now) {
                        Some((id, _)) => ids[f.index] = id,
                        None => unmatched.push((f, waited)),
                    }
                }
                for (f, _) in at_tick
                    .iter()
                    .filter(|(f, _)| f.mark.edge == SpanEdge::Start)
                {
                    let id = self.free_id(now);
                    match id {
                        Some(_) => {
                            // The writer has a solid and a dashed line,
                            // without text, drawn from its beat's start.
                            if f.mark.text {
                                losses.note("line texts");
                            }
                            if f.mark.style == scores_core::LineStyle::Dotted {
                                losses.note("dotted lines, written solid");
                            }
                            if f.mark.after {
                                losses.note(
                                    "lines starting on a grace note after a voice's last note, drawn from that note",
                                );
                            }
                        }
                        None => losses.note("lines over 255 open at once"),
                    }
                    let written_style = match f.mark.style {
                        scores_core::LineStyle::Dotted => scores_core::LineStyle::Solid,
                        other => other,
                    };
                    self.open.push(OpenLine {
                        voice: f.voice,
                        id,
                        style: written_style,
                        at: now,
                    });
                    ids[f.index] = id;
                }
                for (f, waited) in unmatched {
                    let before = waited.then_some(now);
                    // At its note's start, only a line on that note; at
                    // its end, any line of its style begun before.
                    let first = if waited {
                        StopMatch::Style
                    } else {
                        StopMatch::JustStarted
                    };
                    if let Some((id, _)) = self.close(&f, first, before, now) {
                        ids[f.index] = id;
                    } else if !waited && f.end > tick {
                        queue.entry(f.end).or_default().push((f, true));
                    } else if !f.mark.extra {
                        // Readers may not know a stop's style (MusicXML's
                        // bracket stop often omits its line type), so one
                        // finding no line of its style ends one of another.
                        match self.close(&f, StopMatch::Any, before, now) {
                            Some((id, closed_style)) => {
                                let stop_style = match f.mark.style {
                                    scores_core::LineStyle::Dotted => scores_core::LineStyle::Solid,
                                    other => other,
                                };
                                if closed_style != stop_style {
                                    losses.note("line ends closed a different style");
                                }
                                ids[f.index] = id;
                            }
                            None => losses.note("line ends without a start"),
                        }
                    }
                }
            }
            let mut ids = ids.into_iter();
            for &voice_id in &voice_ids {
                let voice = measure.voices.get_mut(&voice_id).expect("a listed voice");
                for beat in &mut voice.beats {
                    beat.events.retain_mut(|event| match event {
                        BeatEvent::SpanLine(line) => match ids.next().flatten() {
                            Some(id) => {
                                line.id = id;
                                true
                            }
                            None => false,
                        },
                        _ => true,
                    });
                }
            }
        }
    }

    /// Ends the newest open line a stop may end (see [`StopMatch`]; an
    /// extra stop's only of its style in its voice), only one starting
    /// `before` a position if given: `Some` its writer id and the closed
    /// line's style, if it has one.
    /// The id isn't reused before the stop's note's end.
    fn close(
        &mut self,
        stop: &FoundMark,
        rule: StopMatch,
        before: Option<(u16, u32)>,
        now: (u16, u32),
    ) -> Option<(Option<u8>, scores_core::LineStyle)> {
        let style = match stop.mark.style {
            scores_core::LineStyle::Dotted => scores_core::LineStyle::Solid,
            other => other,
        };
        let newest = |same_voice: bool, same_style: bool| {
            self.open.iter().rposition(|line| {
                (!same_voice || line.voice == stop.voice)
                    && (!same_style || line.style == style)
                    && before.is_none_or(|b| line.at < b)
                    && (rule != StopMatch::JustStarted || line.at == now)
            })
        };
        let index = match rule {
            _ if stop.mark.extra => newest(true, true),
            StopMatch::OwnVoice | StopMatch::JustStarted => newest(true, true),
            StopMatch::Style => newest(true, true).or_else(|| newest(false, true)),
            StopMatch::Any => newest(true, true)
                .or_else(|| newest(false, true))
                .or_else(|| newest(true, false))
                .or_else(|| newest(false, false)),
        }?;
        let closed = self.open.remove(index);
        if let Some(id) = closed.id {
            self.closing.push((id, (now.0, stop.end)));
        }
        Some((closed.id, closed.style))
    }

    /// The next id no open line has, nor one the writer has yet to close
    /// at `now`, if any is left.
    fn free_id(&mut self, now: (u16, u32)) -> Option<u8> {
        self.closing.retain(|&(_, until)| until > now);
        let mut used = [0u64; 4];
        for line in &self.open {
            if let Some(id) = line.id {
                used[id as usize / 64] |= 1 << (id as usize % 64);
            }
        }
        for &(id, _) in &self.closing {
            used[id as usize / 64] |= 1 << (id as usize % 64);
        }
        for _ in 0..u8::MAX {
            self.next = self.next.wrapping_add(1).max(1);
            if used[self.next as usize / 64] & (1 << (self.next as usize % 64)) == 0 {
                return Some(self.next);
            }
        }
        None
    }

    /// Stops for the lines still open (with a writer id), by voice id.
    fn close_all(&mut self) -> Vec<(u8, BeatEvent)> {
        use guitarpro::model::optimized::effect::{SpanLineEvent, SpanLineKind};
        self.open
            .drain(..)
            .filter_map(|line| {
                let stop = SpanLineEvent {
                    id: line.id?,
                    kind: SpanLineKind::Stop,
                };
                Some((line.voice, BeatEvent::SpanLine(stop)))
            })
            .collect()
    }
}

/// A voice's events as beats. Grace events become grace notes of the beat
/// they precede (or, at the voice's end, follow); what's marked on them -
/// a dynamic, hairpin or chord symbol - belongs to that beat's segment.
/// How a part's notes are written: their interval to sounding pitch, and
/// whether its fingerings are a fretted instrument's left hand.
#[derive(Clone, Copy)]
struct NoteStyle {
    transposition: Transposition,
    fretted: bool,
}

fn voice_beats(
    events: &[Event],
    voice: u8,
    style: NoteStyle,
    measure_rest: &Rest,
    hairpins: &mut HairpinIds,
    span_lines: &mut SpanLines,
    losses: &mut LossReport,
) -> Vec<OptBeat> {
    // The MSCX writer has no tuplets: their notes are written plain.
    losses.note_n("tuplets", tuplet_groups(events).len());
    let mut beats: Vec<OptBeat> = Vec::new();
    let mut graces: Vec<GraceNote> = Vec::new();
    let mut carried: Vec<&Event> = Vec::new();
    for event in events {
        let notes = event_notes(event);
        note_mark_losses(notes, style.transposition, losses);
        if let Event::Rest(rest) = event {
            // MuseScore keeps breath marks in a segment of their own, one
            // element per voice: a rest has one, the first.
            let breaths = rest.articulations.iter().filter(|a| is_breath(a)).count();
            losses.note_n(
                "several breath marks on one rest (first kept)",
                breaths.saturating_sub(1),
            );
            losses.note_n(
                "articulations on rests",
                rest.articulations.iter().filter(|a| !is_breath(a)).count(),
            );
        }
        if notes.first().is_some_and(|n| n.grace) {
            for (i, note) in notes.iter().enumerate() {
                graces.push(GraceNote {
                    note: note_to_optimized(note, style),
                    slash: note.grace_slash,
                    steal_time: None,
                    duration: Some(duration_to_optimized(&note.duration)),
                    with_previous: i > 0,
                    after: false,
                });
            }
            carried.push(event);
            continue;
        }
        let mut beat = event_to_beat(event, style);
        if matches!(event, Event::Rest(_)) {
            // MuseScore can't attach grace notes to a rest.
            losses.note_n("grace notes before a rest", graces.len());
        }
        beat.grace_notes = std::mem::take(&mut graces);
        for grace in carried.drain(..).chain(std::iter::once(event)) {
            add_segment_marks(&mut beat, grace, voice, false, hairpins, span_lines, losses);
        }
        beats.push(beat);
    }
    if carried.is_empty() {
        return beats;
    }
    match beats.last_mut() {
        // Grace notes after the last beat follow it.
        Some(last) => {
            if last.is_staff_rest() {
                losses.note_n("grace notes after a rest", graces.len());
            }
            for mut grace in graces {
                grace.after = true;
                last.grace_notes.push(grace);
            }
            for grace in carried {
                // After the last beat: its marks are at its end.
                add_segment_marks(last, grace, voice, true, hairpins, span_lines, losses);
            }
        }
        // Grace notes alone: on a rest filling the measure, since a grace
        // note needs a beat to belong to. MuseScore can't attach grace
        // notes to a rest, so the MSCX writer drops them; the rest and
        // their marks remain.
        None => {
            let mut beat = event_to_beat(&Event::Rest(measure_rest.clone()), style);
            losses.note_n("grace notes without a main note", graces.len());
            beat.grace_notes = graces;
            for grace in carried {
                add_segment_marks(&mut beat, grace, voice, false, hairpins, span_lines, losses);
            }
            beats.push(beat);
        }
    }
    beats
}

/// An event's chord symbol, dynamic and hairpin mark, onto `beat` (where
/// it has none yet).
/// `after` puts the event's lines at the beat's end (a grace note after it).
fn add_segment_marks(
    beat: &mut OptBeat,
    event: &Event,
    voice: u8,
    after: bool,
    hairpins: &mut HairpinIds,
    span_lines: &mut SpanLines,
    losses: &mut LossReport,
) {
    if let Some(symbol) = event.chord_symbol() {
        if beat.chord.is_none() {
            beat.chord = Some(chord_symbol_to_optimized(symbol));
        } else {
            losses.note("several chord symbols on one beat (first kept)");
        }
    }
    let notes = event_notes(event);
    // Dynamics: from notes, or from a rest's own dynamic field.
    let rest_dynamic = match event {
        Event::Rest(rest) => rest.dynamic.as_ref(),
        _ => None,
    };
    for dynamic in notes
        .iter()
        .filter_map(|n| n.dynamic.as_ref())
        .chain(rest_dynamic)
    {
        if beat.dynamic.is_none() {
            beat.dynamic = Some(dynamic_to_optimized(dynamic));
        } else {
            losses.note("several dynamics on one beat (first kept)");
        }
    }
    // Wedges: from notes, or from a rest's own wedge field.
    let rest_wedge = match event {
        Event::Rest(rest) => rest.wedge,
        _ => None,
    };
    let mut wedges = notes.iter().filter_map(|n| n.wedge).chain(rest_wedge);
    if let Some(wedge) = wedges.next() {
        beat.events.extend(hairpins.event(voice, wedge, losses));
    }
    losses.note_n("several hairpins on one note (one kept)", wedges.count());
    // A line on every note of a chord is the chord's line (as often as a
    // note has it); otherwise each note's is a line of its own. Stops count
    // alike, those beyond a note's own count marked extra: they may be
    // copies of one line's stop.
    let mut lines: Vec<&scores_core::Spanner> = Vec::new();
    for spanner in notes.iter().flat_map(|n| &n.spanners) {
        if matches!(spanner.kind, scores_core::SpannerKind::Line { .. })
            && !lines.contains(&spanner)
        {
            lines.push(spanner);
        }
    }
    for spanner in lines {
        let per_note: Vec<usize> = notes
            .iter()
            .map(|n| n.spanners.iter().filter(|s| *s == spanner).count())
            .collect();
        let least = per_note.iter().copied().min().unwrap_or(0);
        let most = per_note.iter().copied().max().unwrap_or(0);
        let count = if least > 0 {
            most
        } else {
            per_note.iter().sum()
        };
        for i in 0..count {
            let extra = spanner.edge == scores_core::SpanEdge::Stop
                && i >= if least > 0 { least } else { most };
            beat.events
                .extend(span_lines.mark(voice, spanner, extra, after));
        }
    }
}

/// Attach the measure's text directions to the first voice's beats at the
/// matching tick positions.
fn attach_directions(
    directions: &[Direction],
    voices: &mut HashMap<u8, OptVoice>,
    losses: &mut LossReport,
) {
    if directions.is_empty() {
        return;
    }
    let Some(voice) = voices.get_mut(&0) else {
        losses.note_n("text directions", directions.len());
        return;
    };
    if voice.beats.is_empty() {
        losses.note_n("text directions", directions.len());
        return;
    }
    let mut beat_starts: Vec<u32> = Vec::with_capacity(voice.beats.len());
    let mut tick = 0u32;
    for beat in voice.beats.iter() {
        beat_starts.push(tick);
        tick += beat.duration.ticks(TICK_RESOLUTION as u32);
    }
    for dir in directions {
        let target = (dir.position * f64::from(TICK_RESOLUTION)).round() as u32;
        let beat_idx = beat_starts
            .iter()
            .rposition(|&start| start <= target)
            .unwrap_or(0);
        voice.beats[beat_idx].staff_texts.push(StaffText {
            text: dir.text.clone(),
            below: dir.placement == Placement::Below,
        });
    }
}

/// What the MSCX writer drops or approximates of a note's own marks:
/// wavy lines (it has no trill line), delayed turns (written as turns), a
/// grace note's fermata (a fermata belongs to a beat's segment), and
/// pitches outside its octaves 0-9.
fn note_mark_losses(notes: &[Note], transposition: Transposition, losses: &mut LossReport) {
    for note in notes {
        for ornament in &note.ornaments {
            match ornament {
                Ornament::WavyLine => losses.note("wavy lines"),
                Ornament::DelayedTurn | Ornament::DelayedInvertedTurn => {
                    losses.note("delayed turns, written as turns");
                }
                _ => {}
            }
        }
        if note.grace && note.fermata {
            losses.note("fermatas on grace notes");
        }
        losses.note_n(
            "stopped marks",
            note.technical
                .iter()
                .filter(|t| **t == scores_core::Technical::Stopped)
                .count(),
        );
        if !(0..=9).contains(&transposition.sounding(note.pitch).octave) {
            losses.note("notes outside octaves 0 to 9, clamped");
        }
    }
}

/// The tuplets among a voice's events, one ratio per group: a run of
/// events sharing a ratio (grace notes skipped), closed once it fills the
/// span of `normal` notes of a plain value no shorter than its own notes'.
fn tuplet_groups(events: &[Event]) -> Vec<Tuplet> {
    let mut groups = Vec::new();
    // The open group's ratio, length so far and shortest note value.
    let mut open: Option<(Tuplet, f64, f64)> = None;
    for event in events {
        if event_notes(event).first().is_some_and(|n| n.grace) {
            continue;
        }
        let duration = event.duration();
        let Some(tuplet) = duration.tuplet.filter(|t| t.actual != t.normal) else {
            open = None;
            continue;
        };
        let (length, shortest) = match &mut open {
            Some((current, length, shortest)) if *current == tuplet => {
                *length += duration.quarter_length();
                *shortest = shortest.min(duration.base.quarter_length());
                (*length, *shortest)
            }
            _ => {
                groups.push(tuplet);
                let started = (
                    tuplet,
                    duration.quarter_length(),
                    duration.base.quarter_length(),
                );
                open = Some(started);
                (started.1, started.2)
            }
        };
        let unit = length / f64::from(tuplet.normal.max(1));
        let exponent = unit.log2();
        if (exponent - exponent.round()).abs() < 1e-9 && unit >= shortest - 1e-9 {
            open = None;
        }
    }
    groups
}

fn event_notes(event: &Event) -> &[Note] {
    match event {
        Event::Note(n) => std::slice::from_ref(n),
        Event::Chord(notes) => notes,
        Event::Rest(_) => &[],
    }
}

/// MuseScore stores sounding pitches; the model's are written.
fn event_to_beat(event: &Event, style: NoteStyle) -> OptBeat {
    let (notes, duration) = match event {
        Event::Rest(rest) => {
            let breaths: Vec<_> = rest
                .articulations
                .iter()
                .filter(|a| is_breath(a))
                .take(1)
                .collect();
            let notes = if breaths.is_empty() {
                Vec::new()
            } else {
                vec![rest_articulations_note(&breaths)]
            };
            (notes, rest.duration)
        }
        Event::Note(note) => (vec![note_to_optimized(note, style)], note.duration),
        Event::Chord(notes) => (
            notes.iter().map(|n| note_to_optimized(n, style)).collect(),
            notes.first().map(|n| n.duration).unwrap_or_default(),
        ),
    };

    OptBeat {
        tick_offset: 0,
        duration: duration_to_optimized(&duration),
        notes,
        events: Vec::new(),
        dynamic: None,
        slur: event_notes(event)
            .first()
            .and_then(|note| slur_to_optimized(note.slur)),
        lyrics: Vec::new(),
        beam_group: None,
        tuplet: None,
        beams: Vec::new(),
        grace_notes: Vec::new(),
        cue: false,
        chord: None,
        fermata: matches!(event, Event::Rest(rest) if rest.fermata),
        gp_empty: false,
        gp_rest: matches!(event, Event::Rest(_)),
        gp_vibrato: false,
        gp_fade_in: false,
        gp_stroke: None,
        gp_pick_stroke: None,
        gp_beat_flags2: None,
        gp_break_secondary: None,
        gp_slap_effect: None,
        gp_rasgueado: false,
        gp_text: String::new(),
        gp_mix_table: None,
        gp_tremolo_bar: None,
        gp_chord: None,
        staff_texts: Vec::new(),
    }
}

/// A breath mark or caesura: the only articulations the writer puts on a
/// rest (as `<Breath>`, after it).
fn is_breath(articulation: &scores_core::Articulation) -> bool {
    matches!(
        articulation,
        scores_core::Articulation::BreathMark | scores_core::Articulation::Caesura
    )
}

/// A pitchless note carrying a rest's breath marks, so the beat stays a rest.
fn rest_articulations_note(articulations: &[&scores_core::Articulation]) -> OptNote {
    OptNote {
        pitch: None,
        string: None,
        fret: None,
        tie: None,
        techniques: Vec::new(),
        ornaments: Vec::new(),
        articulations: articulations
            .iter()
            .map(|a| articulation_to_optimized(a))
            .collect(),
        left_finger: None,
        right_finger: None,
        fingerings: Vec::new(),
        notehead: None,
        stem: None,
        accidental: None,
        arpeggiate: None,
        display_pitch: None,
        gp_harmonic: None,
        gp_grace: None,
        gp_bend: None,
        gp_trill: None,
        gp_ghost: false,
        gp_duration_percent: 1.0,
        gp_swap_accidentals: false,
        gp_velocity: None,
        gp_note_type_raw: None,
        gp_is_rest: true,
        gp_ornament: None,
        gp_note_duration: None,
        gp_note_tuplet: None,
    }
}

fn note_to_optimized(note: &Note, style: NoteStyle) -> OptNote {
    use guitarpro::model::optimized::note::{Technique, TechniqueKind, TechniqueParams};
    let techniques: Vec<Technique> = note
        .spanners
        .iter()
        .filter(|s| s.edge == scores_core::SpanEdge::Start)
        .filter_map(|s| match &s.kind {
            scores_core::SpannerKind::Glissando { wavy } => Some(Technique {
                kind: TechniqueKind::Glissando,
                params: TechniqueParams::Glissando { chromatic: !wavy },
            }),
            _ => None,
        })
        .collect();
    OptNote {
        pitch: Some(pitch_to_optimized(style.transposition.sounding(note.pitch))),
        string: note.tab.map(|tab| tab.string),
        fret: note.tab.map(|tab| tab.fret),
        tie: match note.tie {
            Tie::Start => Some(TieType::Start),
            Tie::Stop => Some(TieType::End),
            Tie::StartStop => Some(TieType::Continue),
            Tie::None => None,
        },
        techniques,
        ornaments: note.ornaments.iter().map(ornament_to_optimized).collect(),
        articulations: note
            .articulations
            .iter()
            .map(articulation_to_optimized)
            .chain(note.fermata.then_some(OptArticulation::Fermata))
            .chain(note.technical.iter().filter_map(|t| match t {
                scores_core::Technical::UpBow => {
                    Some(OptArticulation::Other("articUpBowAbove".into()))
                }
                scores_core::Technical::DownBow => {
                    Some(OptArticulation::Other("articDownBowAbove".into()))
                }
                _ => None,
            }))
            .collect(),
        left_finger: None,
        right_finger: None,
        // Each fingering as printed, in the instrument's own numbering.
        fingerings: note
            .technical
            .iter()
            .filter_map(|t| fingering_to_optimized(t, style.fretted))
            .collect(),
        notehead: notehead_to_optimized(note.notehead),
        stem: None,
        accidental: None,
        arpeggiate: None,
        display_pitch: None,
        gp_harmonic: None,
        gp_grace: None,
        gp_bend: None,
        gp_trill: None,
        gp_ghost: false,
        gp_duration_percent: 1.0,
        gp_swap_accidentals: false,
        gp_velocity: None,
        gp_note_type_raw: None,
        gp_is_rest: false,
        gp_ornament: None,
        gp_note_duration: None,
        gp_note_tuplet: None,
    }
}

/// A part in a percussion clef is a drum set.
fn is_drum_part(part: &Part) -> bool {
    part.measures
        .iter()
        .find_map(|m| m.attributes.clef)
        .is_some_and(|clef| clef == Clef::Percussion)
}

// ---------------------------------------------------------------------------
// Grand-staff merging
// ---------------------------------------------------------------------------

/// A group of tracks that belong to one original multi-staff part.
struct StaffGroup {
    /// Track index (0-based) of the first staff in the split score.
    first_track: usize,
    /// Number of staves in the original part (>= 2).
    count: u8,
}

/// Compute which tracks in the split score came from multi-staff parts.
fn multi_staff_groups(score: &Score) -> Vec<StaffGroup> {
    let mut groups = Vec::new();
    let mut track = 0usize;
    for part in &score.parts {
        let n = part.staff_count();
        if n > 1 {
            groups.push(StaffGroup {
                first_track: track,
                count: n,
            });
        }
        track += n as usize;
    }
    groups
}

/// Merge the `<Part>` elements in the MSCX XML for multi-staff instruments.
///
/// For each group, the second (and later) Part's `<Staff>` element is moved
/// into the first Part, and the extra `<Part>` element is removed entirely.
/// The master `<Staff>` elements (measure content) are left untouched — they
/// are already separate per staff.
fn merge_grand_staff_parts(mut xml: String, groups: &[StaffGroup]) -> String {
    if groups.is_empty() {
        return xml;
    }

    // Process groups in reverse so earlier byte offsets stay valid.
    for group in groups.iter().rev() {
        let primary_id = group.first_track + 1; // 1-based
        // Forward order so staves appear as 1, 2, 3 (each inserted before
        // <trackName>, pushing the previous ones up).
        for extra in 1..group.count as usize {
            let extra_id = primary_id + extra;

            // --- extract the <Staff> element from the extra Part ---
            let extra_part_open = format!("    <Part id=\"{extra_id}\">");
            let extra_part_close = "      </Part>";
            let Some(part_start) = xml.find(&extra_part_open) else {
                continue;
            };
            let Some(part_end_rel) = xml[part_start..].find(extra_part_close) else {
                continue;
            };
            let part_end = part_start + part_end_rel + extra_part_close.len();
            let part_end = if xml.as_bytes().get(part_end) == Some(&b'\n') {
                part_end + 1
            } else {
                part_end
            };

            let part_block = &xml[part_start..part_end];
            let staff_open = format!("      <Staff id=\"{extra_id}\">");
            let staff_close = "        </Staff>";
            let Some(staff_xml) = part_block.find(&staff_open).and_then(|s| {
                part_block[s..]
                    .find(staff_close)
                    .map(|e| part_block[s..s + e + staff_close.len()].to_string())
            }) else {
                continue;
            };

            // Find the insertion point in the primary Part before removing
            // the extra one, so the Part is only removed when its Staff
            // can actually be relocated.
            let primary_part_open = format!("    <Part id=\"{primary_id}\">");
            let Some(primary_start) = xml.find(&primary_part_open) else {
                continue;
            };
            let track_name_tag = "      <trackName>";
            let Some(tn_rel) = xml[primary_start..].find(track_name_tag) else {
                continue;
            };
            let insert_pos = primary_start + tn_rel;

            // Remove the extra Part, then insert its Staff into the primary.
            xml.replace_range(part_start..part_end, "");
            // Adjust insert_pos: the removal shifted everything after
            // part_start back by the removed length.
            let removed_len = part_end - part_start;
            let insert_pos = if insert_pos > part_start {
                insert_pos - removed_len
            } else {
                insert_pos
            };
            xml.insert_str(insert_pos, &format!("{staff_xml}\n"));
        }
    }

    xml
}
