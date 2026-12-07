use crate::convert::{
    DEFAULT_VELOCITY, SUPPORTED_TUPLETS, dynamic_velocities, ending_bitmask_from_numbers,
    is_grace_event, model_duration_to_gp, model_duration_to_grace, navigation_to_direction,
    symbol_to_chord, tremolo_speed_from_marks, tuplet_groups,
};
use crate::lyrics;
use guitarpro::model::legacy::beat::{BeatEffects, BeatStroke};
use guitarpro::model::legacy::effects::{
    GraceEffect, HarmonicEffect, TremoloPickingEffect, TrillEffect,
};
use guitarpro::model::legacy::headers::Marker;
use guitarpro::model::legacy::key_signature::{DURATION_SIXTEENTH, Duration as GpDuration};
use guitarpro::model::legacy::mix_table::{MixTableChange, MixTableItem};
use guitarpro::model::legacy::note::NoteEffect;
use guitarpro::{
    BeatStatus, BeatStrokeDirection, DirectionSign, Fingering, KeySignature as GpKeySignature,
    MeasureHeader, NoteType, Octave, SlideType, Song as GpSong, TimeSignature as GpTimeSignature,
    Track, Voice, VoiceDirection,
};
use scores_core::{
    Arpeggio, Articulation, Barline, BarlineType, Clef, CreditKind, Dynamic, Event, KeySignature,
    LossReport, Lyric, Measure, Mode, Note, Notehead, Ornament, Part, Placement, Result, Score,
    ScoresError, SpanEdge, SpannerKind, Technical, Tie, TimeSignature, Wedge,
};
use scores_core::{Feature, SpannerType, TechnicalKind, report_unwritten};
use std::collections::{HashMap, HashSet};

/// Frets beyond the neck are not modeled, so pitches out of a string's
/// 0-24 range are clamped to the nearest playable fret on it.
const MAX_FRET: i32 = 24;

#[allow(clippy::field_reassign_with_default)]
pub fn write(score: &Score, losses: &mut LossReport) -> Result<Vec<u8>> {
    let score = scores_core::single_staff_parts(score, losses);
    let score: &Score = &score;
    if score.parts.is_empty() {
        return Err(ScoresError::Unsupported(
            "cannot write an empty score to Guitar Pro format".into(),
        ));
    }
    losses.note_n(
        "transposing instruments, written at concert pitch",
        score
            .parts
            .iter()
            .filter(|p| !p.instrument.transposition.is_none())
            .count(),
    );
    // Tablature is played, not read: frets, keys and chord diagrams are
    // all at sounding pitch.
    let score = &score.at_concert_pitch();
    note_shared_losses(score, losses);
    // Clefs, slurs and barline styles are reported with the other losses.
    report_unwritten(
        score,
        |feature| match feature {
            Feature::Clef(_) | Feature::SlurStyle | Feature::Barline(_) => true,
            Feature::ChurchMode(_)
            | Feature::TimeSymbol(_)
            | Feature::CompositeMeter { .. }
            | Feature::NoteValue(_)
            | Feature::GraceSlash
            | Feature::Cue
            | Feature::ClefChange => false,
            Feature::Lyric
            | Feature::Credit(
                CreditKind::Subtitle | CreditKind::Lyricist | CreditKind::Copyright,
            )
            | Feature::Direction
            | Feature::RehearsalMark => true,
            Feature::Credit(CreditKind::Arranger) | Feature::ShortName => false,
            // Reported with the other ornaments it can't write.
            Feature::TremoloPair => true,
            Feature::Tuning | Feature::TabPosition => true,
            Feature::Piece => false,
            Feature::Technical(
                TechnicalKind::Fingering | TechnicalKind::Harmonic | TechnicalKind::Bowing,
            )
            | Feature::Arpeggio
            | Feature::Spanner(SpannerType::Ottava | SpannerType::Glissando) => true,
            Feature::Technical(
                TechnicalKind::StringNumber | TechnicalKind::OpenOrStopped | TechnicalKind::Other,
            )
            | Feature::Spanner(SpannerType::Pedal | SpannerType::Line) => false,
        },
        losses,
    );

    let mut song = GpSong::default();
    song.name = score.title.clone().unwrap_or_default();
    song.author = score.composer.clone().unwrap_or_default();
    song.subtitle = score.credits.subtitle.clone().unwrap_or_default();
    song.words = score.credits.lyricist.clone().unwrap_or_default();
    song.copyright = score.credits.copyright.clone().unwrap_or_default();
    // `Song::default()` leaves `lyrics.lines` and `channels` empty, but the
    // writer unconditionally indexes 5 lyric lines and each track's
    // `channel_index` into `channels` - fill both in so it doesn't panic.
    song.lyrics.lines = (0..5u8).map(|i| (i, 1u16, String::new())).collect();
    song.channels = (0..64u8)
        .map(|i| guitarpro::audio::midi::MidiChannel {
            channel: i,
            effect_channel: i,
            ..guitarpro::audio::midi::MidiChannel::default()
        })
        .collect();
    song.tempo = tempo_at(score, 0).map_or(120, |bpm| bpm.clamp(1, i16::MAX as u32) as i16);

    let measure_count = score
        .parts
        .iter()
        .map(|p| p.measures.len())
        .max()
        .unwrap_or(0);
    let ending_masks = ending_masks(score, measure_count);
    song.measure_headers = (0..measure_count)
        .map(|index| build_measure_header(score, index, ending_masks[index], losses))
        .collect();
    let mut signs: Vec<DirectionSign> = song
        .measure_headers
        .iter()
        .flat_map(|h| h.directions.iter().cloned())
        .collect();
    let sign_count = signs.len();
    signs.sort();
    signs.dedup();
    losses.note_n(
        "navigation marks used more than once (one kept)",
        sign_count - signs.len(),
    );
    // The program each melodic channel was given, to tell when a later
    // part sharing it replaces an earlier one's.
    let mut programs: HashMap<usize, u8> = HashMap::new();
    song.tracks = score
        .parts
        .iter()
        .enumerate()
        .map(|(index, part)| {
            if is_drum_part(part) {
                if part.instrument.midi_program.is_some() {
                    losses.note("MIDI programs of drum parts");
                }
                // Program 0 on the drum channel is Guitar Pro's drum kit.
                song.channels[DRUM_CHANNEL].instrument = 0;
                return build_track(part, measure_count, DRUM_CHANNEL, losses);
            }
            let channel = melodic_channel(index);
            if let Some(program) = part.instrument.midi_program {
                if programs
                    .insert(channel, program)
                    .is_some_and(|earlier| earlier != program)
                {
                    losses.note("MIDI programs of parts sharing a channel");
                }
                song.channels[channel].instrument = i32::from(program.min(127));
            }
            build_track(part, measure_count, channel, losses)
        })
        .collect();
    write_tempo_changes(score, &mut song, losses);
    write_lyrics(score, &mut song, losses);

    // NOTE: (5, 1, 0) does not round-trip in `guitarpro` 0.4.3 (its
    // version-gated ">5.0.0" fields - RSE master effect / hide_tempo /
    // directions - appear to have a write/read asymmetry that corrupts
    // page_setup on read). (5, 0, 0) does not hit that path.
    song.write((5, 0, 0), None)
        .map_err(|e| ScoresError::Write(format!("failed to serialize Guitar Pro file: {e}")))
}

/// MIDI channel 10, which plays a drum kit.
const DRUM_CHANNEL: usize = 9;

/// The strings a track's notes are placed on, and the highest fret.
#[derive(Clone, Copy)]
struct Fretboard<'a> {
    strings: &'a [(i8, i8)],
    max_fret: i32,
    /// Whether cross noteheads are written as dead notes: not on a drum
    /// track, where a cross is just a drum's notehead.
    dead_notes: bool,
}

/// A part in a percussion clef is a drum track.
fn is_drum_part(part: &Part) -> bool {
    part.measures
        .iter()
        .find_map(|m| m.attributes.clef)
        .is_some_and(|clef| clef == Clef::Percussion)
}

/// The MIDI channel for the `index`th track: each its own (wrapping
/// around after 15 tracks), never a drum channel (the 10th of each port),
/// which would play the track on a drum kit.
fn melodic_channel(index: usize) -> usize {
    let melodic: Vec<usize> = (0..16).filter(|&c| c != DRUM_CHANNEL).collect();
    melodic[index % melodic.len()]
}

/// The tempo a measure starts at, rounded to whole BPM, if it sets one
/// (the first part that does wins).
fn tempo_at(score: &Score, index: usize) -> Option<u32> {
    score
        .parts
        .iter()
        .find_map(|p| p.measures.get(index)?.attributes.tempo)
        .map(|t| t.bpm.round().max(1.0) as u32)
}

/// Tempo changes after the first measure, as a mix table change on the
/// first beat of the first track's measure (a GP tempo change applies to
/// all tracks). GP stores these in a byte, so at most 255 BPM.
fn write_tempo_changes(score: &Score, song: &mut GpSong, losses: &mut LossReport) {
    let mut current = song.tempo as u32;
    for index in 1..song.measure_headers.len() {
        let Some(tempo) = tempo_at(score, index).filter(|&t| t != current) else {
            continue;
        };
        current = tempo;
        let Some(beat) = song
            .tracks
            .first_mut()
            .and_then(|t| t.measures.get_mut(index))
            .and_then(|m| m.voices.first_mut())
            .and_then(|v| v.beats.first_mut())
        else {
            losses.note("tempo changes");
            continue;
        };
        if tempo > 255 {
            losses.note("tempo changes above 255 BPM, clamped");
        }
        beat.effect.mix_table_change = Some(MixTableChange {
            tempo: Some(MixTableItem {
                value: tempo.min(255) as u8,
                ..MixTableItem::default()
            }),
            hide_tempo: false,
            ..MixTableChange::default()
        });
    }
}

/// Time and key signatures, tempo, repeats, endings and barlines are
/// shared by all tracks in Guitar Pro, taken from the first part that has
/// them: what another part sets differently is lost.
fn note_shared_losses(score: &Score, losses: &mut LossReport) {
    let measure_count = score.parts.iter().map(|p| p.measures.len()).max();
    for index in 0..measure_count.unwrap_or(0) {
        let (time_signature, key_signature) = measure_attributes_at(score, index);
        let tempo = tempo_at(score, index);
        let barline = barline_at(score, index);
        let mut measures = score.parts.iter().filter_map(|p| p.measures.get(index));
        // The first part with this measure is the one written.
        measures.next();
        for measure in measures {
            let attributes = &measure.attributes;
            if attributes
                .time_signature
                .is_some_and(|t| t != time_signature)
            {
                losses.note("time signature changes differing between parts");
            }
            if attributes.key_signature.is_some_and(|k| k != key_signature) {
                losses.note("key changes differing between parts");
            }
            if attributes
                .tempo
                .is_some_and(|t| Some(t.bpm.round().max(1.0) as u32) != tempo)
            {
                losses.note("tempo changes differing between parts");
            }
            if measure.barline.repeat_start != barline.repeat_start
                || measure.barline.repeat_end != barline.repeat_end
            {
                losses.note("repeats differing between parts");
            }
            if measure.barline.ending != barline.ending {
                losses.note("endings differing between parts");
            }
            if measure.barline.kind != barline.kind {
                losses.note("barlines differing between parts");
            }
            if measure
                .rehearsal_mark
                .as_ref()
                .is_some_and(|mark| Some(mark) != rehearsal_mark_at(score, index))
            {
                losses.note("rehearsal marks differing between parts");
            }
        }
    }
}

fn measure_attributes_at(score: &Score, index: usize) -> (TimeSignature, KeySignature) {
    // Every part carries its own (sparse) attributes; take the first part
    // that actually has a measure here, and the closest-preceding attribute
    // change on it, defaulting to 4/4 C major if nothing was ever set.
    for part in &score.parts {
        let mut time_signature = None;
        let mut key_signature = None;
        for measure in part.measures.iter().take(index + 1) {
            time_signature = measure.attributes.time_signature.or(time_signature);
            key_signature = measure.attributes.key_signature.or(key_signature);
        }
        if part.measures.len() > index {
            return (
                time_signature.unwrap_or_default(),
                key_signature.unwrap_or_default(),
            );
        }
    }
    (TimeSignature::default(), KeySignature::default())
}

/// Repeats/endings are measure-level in our model but track-shared
/// (`MeasureHeader`) in Guitar Pro's, so - like time/key signature above -
/// the first part with a measure at this index wins.
fn barline_at(score: &Score, index: usize) -> Barline {
    score
        .parts
        .iter()
        .find_map(|part| part.measures.get(index))
        .map(|m| m.barline.clone())
        .unwrap_or_default()
}

/// Guitar Pro marks every measure under an ending bracket with its
/// bitmask, so each bracket's mask is filled across the measures it spans
/// (clamped to the score). Whether it's closed isn't stored: the reader
/// infers that from a repeat-end on its last measure.
fn ending_masks(score: &Score, measure_count: usize) -> Vec<u8> {
    let mut masks = vec![0; measure_count];
    for start in 0..measure_count {
        if let Some(ending) = barline_at(score, start).ending {
            let end = (start + ending.measures.max(1) as usize).min(measure_count);
            masks[start..end].fill(ending_bitmask_from_numbers(&ending.numbers));
        }
    }
    masks
}

/// Navigation marks are track-shared (`MeasureHeader::direction`) in Guitar
/// Pro, so the first part carrying one at this measure wins. A header holds
/// a single direction, so only a measure's first mark is kept.
fn directions_at(score: &Score, index: usize) -> Vec<DirectionSign> {
    let mut directions: Vec<DirectionSign> = score
        .parts
        .iter()
        .filter_map(|part| part.measures.get(index))
        .flat_map(|measure| measure.navigation.iter().copied())
        .map(navigation_to_direction)
        .collect();
    directions.sort();
    directions.dedup();
    directions
}

/// A measure's rehearsal mark, from the first part that has one there (a
/// marker is every track's in Guitar Pro).
fn rehearsal_mark_at(score: &Score, index: usize) -> Option<&String> {
    score
        .parts
        .iter()
        .find_map(|part| part.measures.get(index)?.rehearsal_mark.as_ref())
}

fn build_measure_header(
    score: &Score,
    index: usize,
    ending_mask: u8,
    losses: &mut LossReport,
) -> MeasureHeader {
    let (time_signature, key_signature) = measure_attributes_at(score, index);
    let barline = barline_at(score, index);
    let is_last = score.parts.iter().all(|p| p.measures.len() <= index + 1);
    match barline.kind {
        BarlineType::Regular | BarlineType::LightLight => {}
        BarlineType::HeavyHeavy => losses.note("heavy double barlines, written as double"),
        // Drawn by Guitar Pro itself: a repeat's, the final one, and the
        // one before a repeat.
        BarlineType::LightHeavy if barline.repeat_end.is_some() || is_last => {}
        BarlineType::HeavyLight if barline_at(score, index + 1).repeat_start => {}
        _ => losses.note("barline styles"),
    }
    MeasureHeader {
        number: (index + 1) as u16,
        time_signature: to_gp_time_signature(time_signature),
        key_signature: to_gp_key_signature(key_signature),
        repeat_open: barline.repeat_start,
        // The crate stores the number of *repeats* (play count - 1).
        repeat_close: barline
            .repeat_end
            .map(|times| times.saturating_sub(1).clamp(1, 126) as i8)
            .unwrap_or(-1),
        repeat_alternative: ending_mask,
        // Guitar Pro's only explicit barline style: approximate the
        // double-line styles with it and leave the rest regular (repeat
        // and final barlines are drawn implicitly).
        double_bar: matches!(
            barline.kind,
            BarlineType::LightLight | BarlineType::HeavyHeavy
        ),
        // GP5 allows each sign once per song: if several measures carry
        // the same one, the crate's writer keeps the one playback jumps to.
        directions: directions_at(score, index),
        marker: rehearsal_mark_at(score, index).map(|title| Marker {
            title: title.clone(),
            ..Marker::default()
        }),
        ..MeasureHeader::default()
    }
}

fn to_gp_time_signature(ts: TimeSignature) -> GpTimeSignature {
    GpTimeSignature {
        numerator: ts.beats as i8,
        denominator: GpDuration {
            value: ts.beat_type as u16,
            ..GpDuration::default()
        },
        beams: vec![2, 2, 2, 2],
    }
}

fn to_gp_key_signature(key: KeySignature) -> GpKeySignature {
    GpKeySignature {
        key: key.fifths,
        is_minor: key.mode.major_or_minor() == Mode::Minor,
    }
}

#[allow(clippy::field_reassign_with_default)]
fn build_track(
    part: &Part,
    measure_count: usize,
    channel_index: usize,
    losses: &mut LossReport,
) -> Track {
    let mut track = Track::default();
    track.name = part.name.clone().unwrap_or_else(|| part.id.clone());
    track.channel_index = channel_index;
    let drums = is_drum_part(part);
    if drums {
        // A drum track's frets are General MIDI drum keys, on strings
        // tuned to 0 (as Guitar Pro writes them).
        track.percussion_track = true;
        track.strings = (1..=6).map(|string| (string, 0)).collect();
    } else if !part.tuning.is_empty() {
        let tuning: Vec<i8> = part
            .tuning
            .iter()
            .filter_map(|p| i8::try_from(p.to_midi_number()).ok())
            .collect();
        if tuning.len() == part.tuning.len() && tuning.len() <= 7 {
            track.strings = (1..).zip(tuning).collect();
        } else {
            losses.note("string tunings Guitar Pro can't take");
        }
    }
    track.offset = i32::from(part.capo);
    if !drums {
        note_clef_losses(part, losses);
    }
    let strings = track.strings.clone();
    let board = Fretboard {
        strings: &strings,
        max_fret: if drums { 127 } else { MAX_FRET },
        dead_notes: !drums,
    };
    // Each voice's current velocity carries across measures, so a dynamic
    // keeps applying until the next one; so does whether it's under a slur.
    let mut carries = [VoiceCarry::default(); 2];

    track.measures = (0..measure_count)
        .map(|index| build_measure(part.measures.get(index), index, board, &mut carries, losses))
        .collect();
    track
}

/// Guitar Pro 3-5 have no clefs: a part's clef other than treble, and its
/// clef changes, are lost.
fn note_clef_losses(part: &Part, losses: &mut LossReport) {
    let mut current = Clef::Treble;
    for (index, measure) in part.measures.iter().enumerate() {
        let Some(clef) = measure.attributes.clef else {
            continue;
        };
        if index == 0 {
            if clef != Clef::Treble {
                losses.note("clefs other than treble");
            }
        } else if clef != current {
            losses.note("clef changes");
        }
        current = clef;
    }
}

/// What a voice carries from one measure to the next.
#[derive(Clone, Copy)]
struct VoiceCarry {
    /// The velocity its notes are played at.
    velocity: i16,
    /// Whether it's under a slur.
    in_slur: bool,
    /// Whether that slur crossed a rest already (and was reported lost).
    slur_broken: bool,
    /// The octaves of the ottava it's under.
    ottava: Option<i8>,
}

impl Default for VoiceCarry {
    fn default() -> Self {
        Self {
            velocity: DEFAULT_VELOCITY,
            in_slur: false,
            slur_broken: false,
            ottava: None,
        }
    }
}

/// Guitar Pro always stores exactly 2 voices per measure (`MAX_VOICES`);
/// omitting the second one desyncs the reader for every measure after it.
/// Our model's voices beyond the first 2 (rare) are dropped.
fn build_measure(
    measure: Option<&Measure>,
    index: usize,
    board: Fretboard,
    carries: &mut [VoiceCarry; 2],
    losses: &mut LossReport,
) -> guitarpro::Measure {
    let attrs = measure.map(|m| &m.attributes);
    let time_signature = attrs.and_then(|a| a.time_signature).unwrap_or_default();
    let key_signature = attrs.and_then(|a| a.key_signature).unwrap_or_default();

    if let Some(measure) = measure {
        let extra = measure
            .voices
            .iter()
            .skip(2)
            .filter(|voice| voice.events.iter().any(|e| !matches!(e, Event::Rest(_))));
        losses.note_n("extra voices", extra.count());
    }
    let mut voices: Vec<Voice> = match measure {
        Some(measure) => measure
            .voices
            .iter()
            .take(2)
            .zip(carries.iter_mut())
            .map(|(voice, carry)| Voice {
                measure_index: index as i16,
                beats: build_beats(&voice.events, board, carry, losses),
                directions: VoiceDirection::None,
            })
            .collect(),
        None => vec![Voice {
            measure_index: index as i16,
            beats: vec![whole_rest_beat()],
            directions: VoiceDirection::None,
        }],
    };
    if let Some(measure) = measure {
        write_directions(measure, &mut voices, losses);
    }
    while voices.len() < 2 {
        voices.push(Voice {
            measure_index: index as i16,
            beats: Vec::new(),
            directions: VoiceDirection::None,
        });
    }

    guitarpro::Measure {
        number: index + 1,
        time_signature: to_gp_time_signature(time_signature),
        key_signature: to_gp_key_signature(key_signature),
        voices,
        ..guitarpro::Measure::default()
    }
}

fn whole_rest_beat() -> guitarpro::Beat {
    guitarpro::Beat {
        duration: GpDuration::default(),
        status: BeatStatus::Rest,
        ..guitarpro::Beat::default()
    }
}

/// Converts one voice's events to beats. Grace notes aren't beats of their
/// own in Guitar Pro but an effect on the note they lead into, so a grace
/// event is held back and attached to the next sounding event (Guitar Pro
/// allows one grace per note: of several consecutive grace events only the
/// last is kept, and graces before a rest or the end of the measure are
/// dropped).
fn build_beats(
    events: &[Event],
    board: Fretboard,
    carry: &mut VoiceCarry,
    losses: &mut LossReport,
) -> Vec<guitarpro::Beat> {
    let unsupported = tuplet_groups(events)
        .into_iter()
        .filter(|t| !SUPPORTED_TUPLETS.contains(&(t.actual, t.normal)));
    losses.note_n(
        "tuplets without a Guitar Pro equivalent",
        unsupported.count(),
    );
    let mut beats = Vec::with_capacity(events.len());
    let mut pending_grace: Vec<&Note> = Vec::new();
    for event in events {
        let notes: Vec<&Note> = match event {
            Event::Note(note) => vec![note],
            Event::Chord(notes) => notes.iter().collect(),
            Event::Rest(_) => Vec::new(),
        };
        // A dynamic on a grace note still sets the level for what follows.
        let dynamic = notes
            .iter()
            .find_map(|n| n.dynamic.as_ref())
            .or(match event {
                Event::Rest(rest) => rest.dynamic.as_ref(),
                _ => None,
            });
        if let Some(dynamic) = dynamic {
            note_dynamic_losses(dynamic, carry.velocity, losses);
        }
        let (note_velocity, next_velocity) = dynamic
            .map(|d| dynamic_velocities(d, carry.velocity))
            .unwrap_or((carry.velocity, carry.velocity));
        carry.velocity = next_velocity;

        if notes.first().is_some_and(|n| n.grace) {
            losses.note_n(
                "several grace notes before one note (last kept)",
                pending_grace.len(),
            );
            note_grace_losses(event, &notes, board, losses);
            pending_grace = notes;
            continue;
        }
        if event.duration().dots > 2 {
            losses.note("notes with more than two dots, written with two");
        }
        if let Event::Rest(rest) = event {
            if rest.fermata {
                losses.note("fermatas");
            }
            if matches!(
                rest.wedge,
                Some(Wedge::CrescendoStart | Wedge::DiminuendoStart)
            ) {
                losses.note("hairpins");
            }
            losses.note_n("grace notes before a rest", pending_grace.len());
            pending_grace.clear();
            // A hammer-on into a rest has nothing to land on.
            if carry.in_slur && !carry.slur_broken {
                losses.note("slurs across a rest");
                carry.slur_broken = true;
            }
        }
        let mut beat = build_beat(event, board, note_velocity, losses);
        // A note under a slur, but not its last, hammers on or pulls off
        // to the next one; a slide under one is a legato slide.
        if !notes.is_empty() {
            let starts = notes.iter().any(|n| n.slur.starts());
            let stops = notes.iter().any(|n| n.slur.stops());
            carry.in_slur = starts || (carry.in_slur && !stops);
            carry.slur_broken = false;
            for note in &mut beat.notes {
                let legato = carry.in_slur && note.effect.slides.contains(&SlideType::ShiftSlideTo);
                if legato {
                    for slide in &mut note.effect.slides {
                        if *slide == SlideType::ShiftSlideTo {
                            *slide = SlideType::LegatoSlideTo;
                        }
                    }
                }
                note.effect.hammer = carry.in_slur && !legato;
            }
        }
        beat.octave = ottava_of(notes.first().copied(), carry, losses);
        attach_grace_notes(
            &mut beat,
            &std::mem::take(&mut pending_grace),
            board,
            note_velocity,
            losses,
        );
        beats.push(beat);
    }
    losses.note_n("grace notes at the end of a measure", pending_grace.len());
    beats
}

/// What a dynamic marking loses as one of Guitar Pro's 8 velocity steps,
/// played from `current`.
fn note_dynamic_losses(dynamic: &Dynamic, current: i16, losses: &mut LossReport) {
    match dynamic {
        Dynamic::Pppp | Dynamic::Ppppp | Dynamic::Pppppp | Dynamic::N => {
            losses.note("dynamics softer than ppp, written as ppp");
        }
        Dynamic::Ffff | Dynamic::Fffff | Dynamic::Ffffff => {
            losses.note("dynamics louder than fff, written as fff");
        }
        Dynamic::Sf
        | Dynamic::Fz
        | Dynamic::Rf
        | Dynamic::Rfz
        | Dynamic::Sfz
        | Dynamic::Sffz
        | Dynamic::Fp
        | Dynamic::Sfp
        | Dynamic::Sfpp
        | Dynamic::Sfzp
        | Dynamic::Pf => losses.note("sf and fp dynamics, written as velocity changes"),
        Dynamic::Other(_) => losses.note("dynamics without a Guitar Pro equivalent"),
        // A level already playing changes no velocity, so nothing marks it.
        _ if dynamic_velocities(dynamic, current).0 == current => {
            losses.note("dynamics repeating the current level");
        }
        _ => {}
    }
}

/// A Guitar Pro grace note is only a fret on its main note's string: what
/// else a grace event carries is lost.
fn note_grace_losses(event: &Event, notes: &[&Note], board: Fretboard, losses: &mut LossReport) {
    if event.chord_symbol().is_some() {
        losses.note("chord symbols on grace notes");
    }
    for note in notes {
        losses.note_n("articulations on grace notes", note.articulations.len());
        losses.note_n("ornaments on grace notes", note.ornaments.len());
        note_mark_losses(note, board, losses);
    }
}

/// A note's marks Guitar Pro has nothing for, on a main or grace note:
/// fermatas, hairpins and noteheads other than a dead note's cross.
fn note_mark_losses(note: &Note, board: Fretboard, losses: &mut LossReport) {
    if note.fermata {
        losses.note("fermatas");
    }
    if matches!(
        note.wedge,
        Some(Wedge::CrescendoStart | Wedge::DiminuendoStart)
    ) {
        losses.note("hairpins");
    }
    let dead = board.dead_notes && note.notehead == Notehead::Cross;
    if note.notehead != Notehead::Normal && !dead {
        losses.note("noteheads");
    }
}

/// A main note's articulations and ornaments without a note effect to
/// carry them (see [`make_note`]), and its other lost marks.
fn note_note_losses(note: &Note, board: Fretboard, losses: &mut LossReport) {
    let articulations = note.articulations.iter().filter(|a| {
        !matches!(
            a,
            Articulation::Accent
                | Articulation::StrongAccent
                | Articulation::Staccato
                | Articulation::Scoop
                | Articulation::Plop
                | Articulation::Doit
                | Articulation::Falloff
        )
    });
    losses.note_n(
        "articulations without a Guitar Pro equivalent",
        articulations.count(),
    );
    for ornament in &note.ornaments {
        match ornament {
            Ornament::TrillMark | Ornament::WavyLine | Ornament::Tremolo(..=3) => {}
            Ornament::Tremolo(_) => {
                losses.note("tremolos with more than three strokes, written with three");
            }
            _ => losses.note("ornaments without a Guitar Pro equivalent"),
        }
    }
    let fingerings = note.technical.iter().filter_map(|t| match t {
        Technical::Fingering(finger) => Some(*finger),
        _ => None,
    });
    for (n, finger) in fingerings.enumerate() {
        if n > 0 {
            losses.note("several fingerings on one note (first kept)");
        } else if finger > 4 {
            losses.note("fingerings past the little finger");
        }
    }
    let wavy = note.spanners.iter().filter(|s| {
        matches!(s.kind, SpannerKind::Glissando { wavy: true }) && s.edge == SpanEdge::Start
    });
    losses.note_n("wavy glissandos, written straight", wavy.count());
    note_mark_losses(note, board, losses);
}

/// The octave mark of a beat with `first` its first note: the ottava the
/// voice is under, from the note an ottava starts at to the one it stops
/// at.
fn ottava_of(first: Option<&Note>, carry: &mut VoiceCarry, losses: &mut LossReport) -> Octave {
    let spanners = first.map(|n| n.spanners.as_slice()).unwrap_or_default();
    for spanner in spanners {
        if let (SpannerKind::Ottava(octaves), SpanEdge::Start) = (&spanner.kind, spanner.edge) {
            if !(-2..=2).contains(octaves) {
                losses.note("ottavas beyond two octaves");
            }
            carry.ottava = Some(*octaves);
        }
    }
    let octave = match carry.ottava {
        Some(1) => Octave::Ottava,
        Some(2) => Octave::Quindicesima,
        Some(-1) => Octave::OttavaBassa,
        Some(-2) => Octave::QuindicesimaBassa,
        _ => Octave::None,
    };
    let stops = spanners
        .iter()
        .any(|s| matches!(s.kind, SpannerKind::Ottava(_)) && s.edge == SpanEdge::Stop);
    if stops {
        carry.ottava = None;
    }
    octave
}

/// Puts each of the measure's text directions on the first voice's beat
/// at its position (or the one sounding there): Guitar Pro's beat text.
fn write_directions(measure: &Measure, voices: &mut [Voice], losses: &mut LossReport) {
    if measure.directions.is_empty() {
        return;
    }
    // The first voice's beats are its events but grace notes, in order.
    let mut starts = Vec::new();
    let mut position = 0.0;
    if let Some(voice) = measure.voices.first() {
        for event in voice.events.iter().filter(|e| !is_grace_event(e)) {
            starts.push(position);
            position += event.duration().quarter_length();
        }
    }
    let beats = voices.first_mut().map(|v| &mut v.beats);
    let Some(beats) = beats.filter(|b| b.len() == starts.len() && !b.is_empty()) else {
        losses.note_n("text directions", measure.directions.len());
        return;
    };
    for direction in &measure.directions {
        let at = starts
            .iter()
            .rposition(|&start| start <= direction.position + 1e-9)
            .unwrap_or(0);
        if (starts[at] - direction.position).abs() > 1e-9 {
            losses.note("text directions between beats, moved to one");
        }
        if direction.placement == Placement::Below {
            losses.note("text directions below the staff, written above");
        }
        let text = &mut beats[at].text;
        if !text.is_empty() {
            losses.note("several text directions on one beat (joined)");
            text.push(' ');
        }
        text.push_str(direction.text.trim());
    }
}

/// The lyrics, of the first part that has any: Guitar Pro has five lines
/// of lyrics, each from a measure on, for one track's first voice.
fn write_lyrics(score: &Score, song: &mut GpSong, losses: &mut LossReport) {
    let has_lyrics = |part: &&Part| {
        part.measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.events)
            .any(|e| e.notes().iter().any(|n| !n.lyrics.is_empty()))
    };
    let Some(index) = score.parts.iter().position(|p| has_lyrics(&p)) else {
        return;
    };
    for part in score.parts.iter().skip(index + 1) {
        let count = part
            .measures
            .iter()
            .flat_map(|m| &m.voices)
            .flat_map(|v| &v.events)
            .flat_map(Event::notes)
            .map(|n| n.lyrics.len())
            .sum();
        losses.note_n("lyrics of further parts", count);
    }
    let part = &score.parts[index];
    // The sung beats: each measure's first voice's notes, but grace notes.
    let mut beats: Vec<(usize, &Note)> = Vec::new();
    for (m, measure) in part.measures.iter().enumerate() {
        for (v, voice) in measure.voices.iter().enumerate() {
            for event in &voice.events {
                let Some(first) = event.notes().first() else {
                    continue;
                };
                let lyrics: usize = event.notes().iter().map(|n| n.lyrics.len()).sum();
                if v > 0 {
                    losses.note_n("lyrics outside the first voice", lyrics);
                } else if first.grace {
                    losses.note_n("lyrics on grace notes", lyrics);
                } else {
                    // A chord's lyrics are its first note's.
                    losses.note_n("lyrics", lyrics - first.lyrics.len());
                    beats.push((m, first));
                }
            }
        }
    }
    let lyrics = beats.iter().flat_map(|(_, n)| &n.lyrics);
    losses.note_n(
        "lyric verses beyond the fifth",
        lyrics
            .clone()
            .filter(|l| !(1..=5).contains(&l.verse))
            .count(),
    );
    losses.note_n("lyric labels", lyrics.filter(|l| l.label.is_some()).count());

    song.lyrics.track_choice = (index + 1).min(u8::MAX as usize) as u8;
    for verse in 1..=5u8 {
        let sung: Vec<Option<&Lyric>> = beats
            .iter()
            .map(|(_, note)| {
                let mut of_verse = note.lyrics.iter().filter(|l| l.verse == verse);
                let lyric = of_verse.next();
                losses.note_n("several syllables of a verse on one note", of_verse.count());
                lyric
            })
            .collect();
        let Some(first) = sung.iter().position(Option::is_some) else {
            continue;
        };
        // The line starts at the measure of its first syllable, on that
        // measure's first sung beat.
        let measure = beats[first].0;
        let from = beats
            .iter()
            .position(|(m, _)| *m == measure)
            .unwrap_or(first);
        let line = lyrics::format_line(&sung[from..]);
        song.lyrics.lines[usize::from(verse) - 1] =
            (verse - 1, (measure + 1).min(u16::MAX as usize) as u16, line);
    }
}

fn build_beat(
    event: &Event,
    board: Fretboard,
    velocity: i16,
    losses: &mut LossReport,
) -> guitarpro::Beat {
    let duration = model_duration_to_gp(&event.duration());
    let mut used = HashSet::new();

    let event_notes: &[Note] = match event {
        Event::Rest(_) => &[],
        Event::Note(note) => std::slice::from_ref(note),
        Event::Chord(notes) => notes,
    };
    let notes: Vec<guitarpro::Note> = event_notes
        .iter()
        .filter_map(|note| {
            let placed = assign_string(note, board, &mut used, velocity, losses);
            match placed {
                Some(_) => note_note_losses(note, board, losses),
                None => losses.note("chord notes beyond the string count"),
            }
            placed
        })
        .collect();

    let status = if notes.is_empty() {
        BeatStatus::Rest
    } else {
        BeatStatus::Normal
    };
    // A rolled chord as a strum (rolling upwards: a downstroke, from the
    // lowest string up), and bowings as the pick strokes drawn with them.
    let first = event_notes.first();
    let stroke = match first.and_then(|n| n.arpeggio) {
        Some(Arpeggio::Plain | Arpeggio::Up) => BeatStrokeDirection::Down,
        Some(Arpeggio::Down) => BeatStrokeDirection::Up,
        None => BeatStrokeDirection::None,
    };
    let bowing = event_notes.iter().flat_map(|n| &n.technical);
    let pick_stroke = bowing
        .filter_map(|t| match t {
            Technical::DownBow => Some(BeatStrokeDirection::Down),
            Technical::UpBow => Some(BeatStrokeDirection::Up),
            _ => None,
        })
        .next()
        .unwrap_or(BeatStrokeDirection::None);
    guitarpro::Beat {
        duration,
        notes,
        status,
        effect: BeatEffects {
            chord: event.chord_symbol().map(symbol_to_chord),
            stroke: BeatStroke {
                value: if stroke == BeatStrokeDirection::None {
                    0
                } else {
                    u16::from(DURATION_SIXTEENTH)
                },
                direction: stroke,
                swap: false,
            },
            pick_stroke,
            ..BeatEffects::default()
        },
        ..guitarpro::Beat::default()
    }
}

/// Gives each grace note to the first not-yet-graced note of `beat` whose
/// string can play it (a Guitar Pro grace shares its main note's string);
/// grace notes no string can reach are dropped.
fn attach_grace_notes(
    beat: &mut guitarpro::Beat,
    grace_notes: &[&Note],
    board: Fretboard,
    velocity: i16,
    losses: &mut LossReport,
) {
    for grace in grace_notes {
        let midi = grace.pitch.to_midi_number();
        let target = beat.notes.iter_mut().find_map(|note| {
            if note.effect.grace.is_some() {
                return None;
            }
            let index = usize::try_from(note.string).ok()?.checked_sub(1)?;
            let fret = midi - i32::from(board.strings.get(index)?.1);
            (0..=board.max_fret).contains(&fret).then_some((note, fret))
        });
        if let Some((note, fret)) = target {
            note.effect.grace = Some(GraceEffect {
                fret: fret as i8,
                is_dead: board.dead_notes && grace.notehead == Notehead::Cross,
                duration: model_duration_to_grace(&grace.duration),
                velocity,
                ..GraceEffect::default()
            });
        } else {
            losses.note("grace notes their main note's string can't play");
        }
    }
}

/// Picks the highest string (thinnest/highest-pitched first, matching the
/// default tuning's declaration order) that can play `note` at a fret on
/// the board, falling back to the closest clamped fret on whichever
/// available string comes nearest.
fn assign_string(
    note: &Note,
    board: Fretboard,
    used: &mut HashSet<i8>,
    velocity: i16,
    losses: &mut LossReport,
) -> Option<guitarpro::Note> {
    let midi = note.pitch.to_midi_number();
    // The note's own string and fret, where the track has that string
    // and they give its pitch.
    if let Some(tab) = note.tab {
        let string = i8::try_from(tab.string).ok();
        let own = board
            .strings
            .iter()
            .find(|&&(number, _)| Some(number) == string)
            .filter(|&&(number, tuning)| {
                !used.contains(&number) && i32::from(tuning) + i32::from(tab.fret) == midi
            });
        match own {
            Some(&(number, _)) if i32::from(tab.fret) <= board.max_fret => {
                used.insert(number);
                return Some(make_note(
                    number,
                    i32::from(tab.fret),
                    note,
                    velocity,
                    board.dead_notes,
                ));
            }
            _ => losses.note("tablature positions the track can't play, placed anew"),
        }
    }
    let mut fallback: Option<(i8, i32, i32)> = None;

    for &(string_number, tuning) in board.strings {
        if used.contains(&string_number) {
            continue;
        }
        let fret = midi - i32::from(tuning);
        if (0..=board.max_fret).contains(&fret) {
            used.insert(string_number);
            return Some(make_note(
                string_number,
                fret,
                note,
                velocity,
                board.dead_notes,
            ));
        }
        let clamped = fret.clamp(0, board.max_fret);
        let distance = (fret - clamped).abs();
        if fallback.is_none_or(|(_, _, best)| distance < best) {
            fallback = Some((string_number, clamped, distance));
        }
    }

    fallback.map(|(string_number, fret, _)| {
        losses.note(if fret == 0 {
            "notes below the lowest string, clamped"
        } else {
            "notes beyond fret 24, clamped"
        });
        used.insert(string_number);
        make_note(string_number, fret, note, velocity, board.dead_notes)
    })
}

/// Maps articulations/ornaments onto the note-effect flags this crate
/// models (the inverse of the reader's `apply_note_effect`); everything
/// else in our vocabulary has no guitar-tab equivalent and is dropped.
fn make_note(
    string: i8,
    fret: i32,
    note: &Note,
    velocity: i16,
    dead_notes: bool,
) -> guitarpro::Note {
    // A glissando slides to the next note (made a legato slide under a
    // slur by the caller).
    let glissando = note
        .spanners
        .iter()
        .any(|s| matches!(s.kind, SpannerKind::Glissando { .. }) && s.edge == SpanEdge::Start);
    let slides = glissando
        .then_some(SlideType::ShiftSlideTo)
        .into_iter()
        .chain(
            note.articulations
                .iter()
                .filter_map(|articulation| match articulation {
                    Articulation::Scoop => Some(SlideType::IntoFromBelow),
                    Articulation::Plop => Some(SlideType::IntoFromAbove),
                    Articulation::Doit => Some(SlideType::OutUpWards),
                    Articulation::Falloff => Some(SlideType::OutDownwards),
                    _ => None,
                }),
        )
        .collect();
    let finger = note.technical.iter().find_map(|t| match t {
        Technical::Fingering(0) => Some(Fingering::Thumb),
        Technical::Fingering(1) => Some(Fingering::Index),
        Technical::Fingering(2) => Some(Fingering::Middle),
        Technical::Fingering(3) => Some(Fingering::Annular),
        Technical::Fingering(4) => Some(Fingering::Little),
        _ => None,
    });
    let has_trill = note.ornaments.contains(&Ornament::TrillMark);
    let tremolo = note.ornaments.iter().find_map(|o| match o {
        Ornament::Tremolo(marks) => Some(*marks),
        _ => None,
    });
    let effect = NoteEffect {
        accentuated_note: note.articulations.contains(&Articulation::Accent),
        heavy_accentuated_note: note.articulations.contains(&Articulation::StrongAccent),
        staccato: note.articulations.contains(&Articulation::Staccato),
        slides,
        // A trill alternates with a higher fret on the same string; our
        // trill mark doesn't say by how much, so assume a whole step. Its
        // `duration` must be one of the crate's recognized trill speeds
        // (16th/32nd/64th); 16th is the common default.
        trill: has_trill.then(|| TrillEffect {
            fret: (fret + 2).min(MAX_FRET) as i8,
            duration: GpDuration {
                value: 16,
                ..GpDuration::default()
            },
        }),
        tremolo_picking: tremolo.map(|marks| TremoloPickingEffect {
            duration: GpDuration {
                value: tremolo_speed_from_marks(marks),
                ..GpDuration::default()
            },
        }),
        // A wavy line alongside a trill mark is the trill's own extension
        // line, not vibrato.
        vibrato: !has_trill && note.ornaments.contains(&Ornament::WavyLine),
        left_hand_finger: finger.unwrap_or(Fingering::Open),
        harmonic: note
            .technical
            .contains(&Technical::Harmonic)
            .then(HarmonicEffect::default),
        ..NoteEffect::default()
    };
    guitarpro::Note {
        value: fret as i16,
        velocity,
        string,
        effect,
        // A tied-into note only sustains, so it can't also be dead.
        kind: if matches!(note.tie, Tie::Stop | Tie::StartStop) {
            NoteType::Tie
        } else if dead_notes && note.notehead == Notehead::Cross {
            NoteType::Dead
        } else {
            NoteType::Normal
        },
        ..guitarpro::Note::default()
    }
}
