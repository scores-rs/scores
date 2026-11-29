//! Converts a [`midly`] `Smf` into a [`Score`].
//!
//! MIDI has no notion of bar lines, ties or notated durations - only ticks -
//! so this reconstructs them heuristically: note on/off pairs are turned
//! into (possibly tied) runs of notated durations that add up to the exact
//! tick length, gaps between notes become rests, and measures are cut every
//! time the accumulated length reaches the time signature's length in
//! effect at that point. Tempo/time-signature `Meta` messages are read from
//! every track with their absolute tick position, and each part's own
//! measure-cutting walk (independent per part, so `Meta` messages found in
//! a non-conductor track are still honoured) records a change on whichever
//! measure its tick falls at the start of - mirroring how a notated score
//! only marks a change on the measure where it happens (a change undone
//! before the next measure starts isn't recorded). Simultaneous notes
//! with the same start/end tick become a chord (using the first note's
//! velocity for the whole chord). Tracks with no note events (e.g. a pure
//! conductor track) are not turned into parts. `SMPTE`-based timing is not
//! supported. Key signatures are read the same way as time signatures:
//! from every track, each on the measure its tick starts.
//!
//! Note velocity is bucketed into a [`Dynamic`] marking, written on a note
//! only when it changes from the previous one (as a score would notate it),
//! via [`velocity_to_dynamic`]. A single note (or chord) whose velocity is
//! exactly the writer's accent/strong-accent boost above the surrounding
//! level, and which the next note doesn't stay at, is read as that
//! [`Articulation`](scores_core::Articulation) instead of a dynamic change (see [`crate::performance`]).
//!
//! What the writer stores as annotations is read back: a `Text` event whose
//! text is a chord symbol in its canonical form (`ChordSymbol::parse` then
//! `to_string` gives the same text - so e.g. lyrics or copyright text aren't
//! mistaken for chords) becomes the chord symbol of the event sounding at
//! that tick, and a fermata `Marker` sets `fermata` on the event starting
//! there - and undoes the writer's fermata tempo dip at that tick.
//!
//! Other texts are read too: in a part's own track, a `Lyric` event
//! becomes the first-verse syllable of the note struck at (or next after)
//! its tick (a trailing `-` means the word goes on, see
//! [`Syllabic::after`]), any other `Text` a [`Direction`] in the measure
//! it falls in, and sustain-pedal presses/releases (controller 64)
//! [`SpannerKind::Pedal`] lines (see [`attach_extras`]). `Marker` events
//! in any track (but the fermata marker) become rehearsal marks at the
//! start of their measure, in every part; the first `Copyright` event is
//! the score's copyright. A track's first `ProgramChange` is its part's
//! [`Instrument::midi_program`], and a track whose notes are all on the
//! percussion channel (10) gets a [`Clef::Percussion`].
//!
//! Not read: multiple voices, ornaments, articulations other than accents
//! (a staccato note just reads as a shorter note plus a rest), grace notes
//! (indistinguishable from genuinely short notes), barline style, and
//! repeat/ending/navigation structure - the writer unrolls that, so a file
//! written by this plugin reads back as the unrolled measure sequence.
//!
//! What the file holds that isn't read (later program changes,
//! controllers other than sustain, pitch bend, texts and lyrics in tracks
//! without notes, SysEx, ...)
//! and what the measure reconstruction approximates (notes across
//! barlines, overlapping notes, tuplet rhythms, tempo changes moved to a
//! barline) is noted in the [`LossReport`].

use crate::dynamics::velocity_to_dynamic;
use crate::performance::{FERMATA_MARKER, FERMATA_STRETCH, accent_from_boost};
use midly::{MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};
use scores_core::{
    ChordSymbol, Clef, Credits, Direction, Duration, Dynamic, Event, Instrument, KeySignature,
    LossReport, Lyric, Measure, MeasureAttributes, Mode, Note, NoteValue, Part, Pitch, Placement,
    Rest, Result, Score, ScoresError, SpanEdge, Spanner, SpannerKind, Syllabic, Tempo, Tie,
    TimeSignature,
};
use std::collections::{BTreeSet, HashMap, HashSet};

/// The General MIDI percussion channel (channel 10, counted from 1).
pub(crate) const PERCUSSION_CHANNEL: u8 = 9;

/// The sustain pedal's controller number.
pub(crate) const SUSTAIN_PEDAL: u8 = 64;

pub fn read(data: &[u8], losses: &mut LossReport) -> Result<Score> {
    let smf =
        Smf::parse(data).map_err(|e| ScoresError::Parse(format!("invalid MIDI file: {e}")))?;

    let ppq = match smf.header.timing {
        Timing::Metrical(ticks_per_beat) => u16::from(ticks_per_beat) as f64,
        Timing::Timecode(..) => {
            return Err(ScoresError::Unsupported(
                "SMPTE timecode-based MIDI timing is not supported".into(),
            ));
        }
    };

    let mut title: Option<String> = None;
    let mut copyright: Option<String> = None;
    let mut rehearsal_marks: Vec<(u32, String)> = Vec::new();
    let mut raw_tempos: Vec<(u32, u32)> = Vec::new();
    let mut fermata_ticks: HashSet<u32> = HashSet::new();
    let mut time_sig_changes: Vec<(u32, TimeSignature)> = Vec::new();
    let mut key_signatures: Vec<(u32, KeySignature)> = Vec::new();

    for track in &smf.tracks {
        note_track_losses(track, losses);
        let mut abs_tick: u32 = 0;
        for event in track {
            abs_tick += u32::from(event.delta);
            let TrackEventKind::Meta(meta) = event.kind else {
                continue;
            };
            match meta {
                MetaMessage::TrackName(name) if title.is_none() => {
                    title = decode_name(name);
                }
                MetaMessage::Copyright(text) => match &copyright {
                    None => copyright = decode_name(text),
                    Some(_) => losses.note("copyright notices"),
                },
                MetaMessage::Marker(text) if !is_fermata_marker(text) => {
                    if let Some(mark) = decode_name(text)
                        && !rehearsal_marks.contains(&(abs_tick, mark.clone()))
                    {
                        rehearsal_marks.push((abs_tick, mark));
                    }
                }
                MetaMessage::Tempo(micros_per_quarter) => {
                    raw_tempos.push((abs_tick, u32::from(micros_per_quarter)));
                }
                MetaMessage::Marker(text) if is_fermata_marker(text) => {
                    fermata_ticks.insert(abs_tick);
                }
                MetaMessage::TimeSignature(beats, beat_type_pow2, _, _) => {
                    time_sig_changes
                        .push((abs_tick, TimeSignature::new(beats, 1u8 << beat_type_pow2)));
                }
                MetaMessage::KeySignature(fifths, minor) => {
                    let key = KeySignature {
                        fifths,
                        mode: if minor { Mode::Minor } else { Mode::Major },
                    };
                    key_signatures.push((abs_tick, key));
                }
                _ => {}
            }
        }
    }

    rehearsal_marks.sort_by_key(|(tick, _)| *tick);

    // A tempo change at a fermata marker is the writer's fermata dip (or a
    // change inside one): dividing the micros back is exact.
    let tempo_changes: Vec<(u32, Tempo)> = raw_tempos
        .into_iter()
        .map(|(tick, micros)| {
            if fermata_ticks.contains(&tick) {
                (tick, micros / FERMATA_STRETCH)
            } else {
                (tick, micros)
            }
        })
        .filter(|&(_, micros)| micros > 0)
        .map(|(tick, micros)| {
            (
                tick,
                Tempo {
                    bpm: (60_000_000.0 / micros as f64) as f32,
                },
            )
        })
        .collect();

    let tempo_template = AttributeTimeline::new(tempo_changes, Tempo::default());
    let time_sig_template = AttributeTimeline::new(time_sig_changes, TimeSignature::default());
    let key_template = AttributeTimeline::new(key_signatures, KeySignature::default());

    let mut parts = Vec::new();
    let mut reconstruction = LossReport::new();
    for track in &smf.tracks {
        let mut track_name: Option<String> = None;
        let mut abs_tick: u32 = 0;
        let mut open: HashMap<u8, Vec<(u32, u8)>> = HashMap::new();
        let mut spans: Vec<(u32, u32, u8, u8)> = Vec::new();
        let mut annotations = Annotations::default();
        let mut extras = TrackExtras::default();
        let mut program: Option<u8> = None;
        let mut note_channels = BTreeSet::new();
        let mut pedal_down = false;

        for event in track {
            abs_tick += u32::from(event.delta);
            match event.kind {
                TrackEventKind::Meta(MetaMessage::TrackName(name)) => {
                    track_name = decode_name(name).or(track_name);
                }
                TrackEventKind::Meta(MetaMessage::Text(text)) => {
                    if let Some(symbol) = decode_chord_symbol(text) {
                        annotations.chord_symbols.push((abs_tick, symbol));
                    } else if let Some(text) = decode_name(text) {
                        extras.directions.push((abs_tick, text));
                    }
                }
                TrackEventKind::Meta(MetaMessage::Lyric(text)) => {
                    if let Ok(text) = std::str::from_utf8(text) {
                        extras.lyrics.push((abs_tick, text.to_string()));
                    }
                }
                TrackEventKind::Midi {
                    message: MidiMessage::ProgramChange { program: number },
                    ..
                } => match program {
                    None => program = Some(u8::from(number)),
                    Some(first) if first != u8::from(number) => {
                        reconstruction.note("MIDI program changes");
                    }
                    Some(_) => {}
                },
                TrackEventKind::Midi {
                    message: MidiMessage::Controller { controller, value },
                    ..
                } if u8::from(controller) == SUSTAIN_PEDAL => {
                    let down = u8::from(value) >= 64;
                    if down != pedal_down {
                        extras.pedal.push((abs_tick, down));
                        pedal_down = down;
                    }
                }
                TrackEventKind::Meta(MetaMessage::Marker(text)) if is_fermata_marker(text) => {
                    annotations.fermatas.push(abs_tick);
                }
                TrackEventKind::Midi {
                    message: MidiMessage::NoteOn { key, vel },
                    ..
                } => {
                    let key = u8::from(key);
                    let vel = u8::from(vel);
                    if vel > 0 {
                        if let TrackEventKind::Midi { channel, .. } = event.kind {
                            note_channels.insert(u8::from(channel));
                        }
                        open.entry(key).or_default().push((abs_tick, vel));
                    } else if let Some((start, velocity)) = open.get_mut(&key).and_then(Vec::pop) {
                        spans.push((start, abs_tick, key, velocity));
                    }
                }
                TrackEventKind::Midi {
                    message: MidiMessage::NoteOff { key, .. },
                    ..
                } => {
                    let key = u8::from(key);
                    if let Some((start, velocity)) = open.get_mut(&key).and_then(Vec::pop) {
                        spans.push((start, abs_tick, key, velocity));
                    }
                }
                _ => {}
            }
        }

        if spans.is_empty() {
            reconstruction.note_n("lyrics", extras.lyrics.len());
            reconstruction.note_n("text directions", extras.directions.len());
            continue;
        }
        let unended = open.values().map(Vec::len).sum();
        reconstruction.note_n("notes without an end, dropped", unended);

        spans.sort_by_key(|(start, _, key, _)| (*start, *key));
        annotations.chord_symbols.sort_by_key(|(tick, _)| *tick);
        annotations.fermatas.sort_unstable();
        let mut time_sig_tl = time_sig_template.clone();
        let mut tempo_tl = tempo_template.clone();
        let mut key_tl = key_template.clone();
        let mut measures = build_measures(
            &spans,
            &annotations,
            ppq,
            &mut Timelines {
                time_signature: &mut time_sig_tl,
                tempo: &mut tempo_tl,
                key: &mut key_tl,
            },
            &mut reconstruction,
        );
        attach_extras(&mut measures, &extras, ppq, &mut reconstruction);
        let moved = place_rehearsal_marks(&mut measures, &rehearsal_marks, ppq);
        if parts.is_empty() {
            reconstruction.note_n(
                "rehearsal marks within a measure, moved to its start",
                moved,
            );
        }
        if note_channels.len() == 1
            && note_channels.contains(&PERCUSSION_CHANNEL)
            && let Some(first) = measures.first_mut()
        {
            first.attributes.clef = Some(Clef::Percussion);
        }
        // Every part walks the same tempo/time-signature changes; report
        // the ones moved to a barline once, as the first part's walk saw them.
        if parts.is_empty() {
            reconstruction.note_n(
                "time signature changes within a measure, moved to the next barline",
                time_sig_tl.moved,
            );
            reconstruction.note_n(
                "tempo changes within a measure, moved to the next barline",
                tempo_tl.moved,
            );
            reconstruction.note_n(
                "key changes within a measure, moved to the next barline",
                key_tl.moved,
            );
        }

        parts.push(Part {
            capo: 0,
            tuning: Vec::new(),
            staves: 1,
            short_name: None,
            id: format!("P{}", parts.len() + 1),
            name: track_name,
            measures,
            instrument: Instrument {
                midi_program: program,
                ..Default::default()
            },
        });
    }

    if parts.is_empty() {
        return Err(ScoresError::Parse(
            "MIDI file contains no note events".into(),
        ));
    }
    losses.merge(&reconstruction);

    for part in &mut parts {
        if let Some(first) = part.measures.first_mut() {
            first.attributes.clef.get_or_insert(Clef::Treble);
        }
    }

    Ok(Score {
        pieces: Vec::new(),
        credits: Credits {
            copyright,
            ..Credits::default()
        },
        title,
        composer: None,
        parts,
    })
}

/// Notes what one track holds that nothing reads: controllers other than
/// the sustain pedal, pitch bend, aftertouch, SysEx, instrument names, cue
/// points, percussion-channel notes (read as pitches) and notes on more
/// than one channel (merged into one part). Texts and lyrics in a track
/// without notes, and later program changes, are noted where they are read.
fn note_track_losses(track: &[TrackEvent<'_>], losses: &mut LossReport) {
    let mut pedal_down = [false; 16];
    let mut bent = [false; 16];
    let mut note_channels = BTreeSet::new();
    for event in track {
        match event.kind {
            TrackEventKind::Midi { channel, message } => {
                let channel = u8::from(channel);
                let index = usize::from(channel);
                match message {
                    MidiMessage::NoteOn { vel, .. } if u8::from(vel) > 0 => {
                        note_channels.insert(channel);
                        if channel == PERCUSSION_CHANNEL {
                            losses.note("percussion notes, read as pitches");
                        }
                    }
                    MidiMessage::NoteOn { .. } | MidiMessage::NoteOff { .. } => {}
                    // The first program is read, later changes noted.
                    MidiMessage::ProgramChange { .. } => {}
                    MidiMessage::Controller { controller, value } => {
                        let down = u8::from(value) >= 64;
                        match u8::from(controller) {
                            // Sustain is read; sostenuto and soft pedal:
                            // count presses.
                            SUSTAIN_PEDAL => {}
                            66 | 67 => {
                                if down && !pedal_down[index] {
                                    losses.note("pedal marks");
                                }
                                pedal_down[index] = down;
                            }
                            7 => losses.note("volume changes"),
                            10 => losses.note("pan settings"),
                            11 => losses.note("expression changes"),
                            // Bank select, (N)RPN setup and channel mode
                            // messages configure the player, not the music.
                            0 | 32 | 6 | 38 | 96..=101 | 120..=127 => {}
                            _ => losses.note("other controller changes"),
                        }
                    }
                    MidiMessage::PitchBend { bend } => {
                        let is_bent = bend.as_int() != 0;
                        if is_bent && !bent[index] {
                            losses.note("pitch bends");
                        }
                        bent[index] = is_bent;
                    }
                    MidiMessage::Aftertouch { .. } | MidiMessage::ChannelAftertouch { .. } => {
                        losses.note("aftertouch");
                    }
                }
            }
            TrackEventKind::SysEx(_) => losses.note("system exclusive messages"),
            TrackEventKind::Escape(_) => {}
            TrackEventKind::Meta(meta) => match meta {
                MetaMessage::InstrumentName(_) => losses.note("instrument names"),
                MetaMessage::CuePoint(_) => losses.note("cue points"),
                // Read, or technical (ports, sequencer data, end of track).
                _ => {}
            },
        }
    }
    losses.note_n(
        "MIDI channels merged into one part",
        note_channels.len().saturating_sub(1),
    );
}

fn decode_name(raw: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(raw).ok()?.trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn is_fermata_marker(raw: &[u8]) -> bool {
    std::str::from_utf8(raw).is_ok_and(|text| text.trim().eq_ignore_ascii_case(FERMATA_MARKER))
}

/// A chord symbol, only if `raw` is exactly its canonical text form.
fn decode_chord_symbol(raw: &[u8]) -> Option<ChordSymbol> {
    let text = std::str::from_utf8(raw).ok()?.trim();
    ChordSymbol::parse(text).filter(|symbol| symbol.to_string() == text)
}

/// A track's chord symbol `Text` and fermata `Marker` events, sorted by tick.
#[derive(Default)]
struct Annotations {
    chord_symbols: Vec<(u32, ChordSymbol)>,
    fermatas: Vec<u32>,
}

/// One part's walk through the file's time signature, tempo and key
/// changes.
struct Timelines<'a> {
    time_signature: &'a mut AttributeTimeline<TimeSignature>,
    tempo: &'a mut AttributeTimeline<Tempo>,
    key: &'a mut AttributeTimeline<KeySignature>,
}

/// A track's lyrics, non-chord texts and sustain pedal presses (`true`)
/// and releases, by tick, in file order.
#[derive(Default)]
struct TrackExtras {
    lyrics: Vec<(u32, String)>,
    directions: Vec<(u32, String)>,
    pedal: Vec<(u32, bool)>,
}

/// Where an event of a single-voice measure list sits.
struct Slot {
    measure: usize,
    event: usize,
    start: u32,
    end: u32,
}

/// Every event's measure, index and tick span, from the notated lengths
/// (the same ones [`build_measures`] cut measures by).
fn slots(measures: &[Measure], ppq: f64) -> Vec<Slot> {
    let mut out = Vec::new();
    let mut tick = 0;
    for (m, measure) in measures.iter().enumerate() {
        let Some(voice) = measure.voices.first() else {
            continue;
        };
        for (e, event) in voice.events.iter().enumerate() {
            let end = tick + event_ticks(event.duration(), ppq);
            out.push(Slot {
                measure: m,
                event: e,
                start: tick,
                end,
            });
            tick = end;
        }
    }
    out
}

/// Each measure's start tick.
fn measure_starts(measures: &[Measure], ppq: f64) -> Vec<u32> {
    let mut starts = Vec::with_capacity(measures.len());
    let mut tick = 0;
    for measure in measures {
        starts.push(tick);
        tick += measure
            .voices
            .first()
            .map(|v| {
                v.events
                    .iter()
                    .map(|e| event_ticks(e.duration(), ppq))
                    .sum()
            })
            .unwrap_or(0);
    }
    starts
}

/// The measure `tick` falls in (the last one past the end).
fn measure_at(starts: &[u32], tick: u32) -> usize {
    starts
        .partition_point(|&start| start <= tick)
        .saturating_sub(1)
}

/// The first note of `slot`'s event, unless it's a rest.
fn first_note<'a>(measures: &'a mut [Measure], slot: &Slot) -> Option<&'a mut Note> {
    measures[slot.measure].voices[0].events[slot.event]
        .notes_mut()
        .first_mut()
}

/// Whether `slot`'s event is a struck note or chord (not a rest or a tied
/// continuation).
fn is_struck(measures: &[Measure], slot: &Slot) -> bool {
    measures[slot.measure].voices[0].events[slot.event]
        .notes()
        .first()
        .is_some_and(|n| matches!(n.tie, Tie::None | Tie::Start))
}

/// Puts a track's lyrics on the note struck at (or next after) their
/// tick, its texts into the measure they fall in as directions, and its
/// sustain pedal as [`SpannerKind::Pedal`] lines: a press starts one on
/// the note sounding at (or next after) it, a release stops it on the last
/// note struck before it - or, when the pedal goes straight down again
/// (a pedal change), on the note struck right there.
fn attach_extras(
    measures: &mut [Measure],
    extras: &TrackExtras,
    ppq: f64,
    losses: &mut LossReport,
) {
    let slots = slots(measures, ppq);
    let starts = measure_starts(measures, ppq);

    let mut continues = false;
    for (tick, raw) in &extras.lyrics {
        let text = raw.trim_matches(|c: char| c.is_whitespace() || matches!(c, '/' | '\\'));
        if text.is_empty() {
            continue;
        }
        let (text, hyphen) = match text.strip_suffix('-') {
            Some(stem) => (stem.trim_end(), true),
            None => (text, false),
        };
        let syllabic = Syllabic::after(continues, hyphen);
        continues = hyphen;
        let target = slots
            .iter()
            .find(|slot| slot.end > *tick && is_struck(measures, slot));
        let Some(note) = target.and_then(|slot| first_note(measures, slot)) else {
            losses.note("lyrics");
            continue;
        };
        if note.lyrics.is_empty() {
            note.lyrics.push(Lyric {
                syllabic,
                ..Lyric::new(1, text)
            });
        } else {
            losses.note("lyrics");
        }
    }

    for (tick, text) in &extras.directions {
        let index = measure_at(&starts, *tick);
        let Some(measure) = measures.get_mut(index) else {
            losses.note("text directions");
            continue;
        };
        measure.directions.push(Direction {
            position: tick.saturating_sub(starts[index]) as f64 / ppq,
            text: text.clone(),
            placement: Placement::Above,
            staff: 0,
        });
    }

    let pedal = SpannerKind::Pedal { line: false };
    for (index, &(tick, down)) in extras.pedal.iter().enumerate() {
        let target = if down {
            slots
                .iter()
                .find(|slot| slot.end > tick && is_struck(measures, slot))
        } else if extras.pedal.get(index + 1) == Some(&(tick, true)) {
            slots
                .iter()
                .find(|slot| slot.start >= tick && is_struck(measures, slot))
        } else {
            slots
                .iter()
                .rev()
                .find(|slot| slot.start < tick && is_struck(measures, slot))
        };
        let edge = if down {
            SpanEdge::Start
        } else {
            SpanEdge::Stop
        };
        match target.and_then(|slot| first_note(measures, slot)) {
            Some(note) => note.spanners.push(Spanner {
                kind: pedal.clone(),
                edge,
            }),
            None if down => losses.note("pedal marks"),
            None => {}
        }
    }
}

/// Puts each rehearsal mark at the start of the measure its tick falls in,
/// returning how many were inside a measure rather than at its start.
fn place_rehearsal_marks(measures: &mut [Measure], marks: &[(u32, String)], ppq: f64) -> usize {
    let starts = measure_starts(measures, ppq);
    let mut moved = 0;
    for (tick, mark) in marks {
        let index = measure_at(&starts, *tick);
        let Some(measure) = measures.get_mut(index) else {
            continue;
        };
        if starts[index] != *tick {
            moved += 1;
        }
        match &mut measure.rehearsal_mark {
            Some(existing) => {
                existing.push(' ');
                existing.push_str(mark);
            }
            None => measure.rehearsal_mark = Some(mark.clone()),
        }
    }
    moved
}

/// A value (tempo or time signature) that changes at specific absolute tick
/// positions, advanced as a part's own tick cursor moves forward. Cloned
/// once per part from a shared template built from the whole file's `Meta`
/// messages, so each part's own measure-cutting walk sees the same global
/// changes but tracks "did this change since MY last measure" independently.
#[derive(Clone)]
struct AttributeTimeline<T> {
    changes: Vec<(u32, T)>,
    index: usize,
    current: T,
    /// Changes applied at a later measure start than their own tick.
    moved: usize,
}

impl<T: Copy + PartialEq> AttributeTimeline<T> {
    fn new(mut changes: Vec<(u32, T)>, default: T) -> Self {
        changes.sort_by_key(|(tick, _)| *tick);
        let mut timeline = Self {
            changes,
            index: 0,
            current: default,
            moved: 0,
        };
        timeline.advance_to(0);
        timeline
    }

    /// Applies every not-yet-applied change at or before `tick`, returning
    /// whether the current value actually changed.
    fn advance_to(&mut self, tick: u32) -> bool {
        let before = self.current;
        while self.index < self.changes.len() && self.changes[self.index].0 <= tick {
            let (change_tick, value) = self.changes[self.index];
            if change_tick < tick && value != self.current {
                self.moved += 1;
            }
            self.current = value;
            self.index += 1;
        }
        self.current != before
    }
}

fn measure_quarter_length(ts: TimeSignature) -> f64 {
    ts.beats as f64 * 4.0 / ts.beat_type as f64
}

fn tick_threshold(ts: TimeSignature, ppq: f64) -> u32 {
    (measure_quarter_length(ts) * ppq).round().max(1.0) as u32
}

fn event_ticks(duration: Duration, ppq: f64) -> u32 {
    (duration.quarter_length() * ppq).round().max(1.0) as u32
}

/// Notes a length (in quarter notes) that tied plain durations can't add up
/// to but a tuplet could (a triplet, quintuplet or septuplet of a plain or
/// dotted value). Other inexact lengths are left alone: they are played
/// timing, not a notated rhythm.
fn note_tuplet_length(quarters: f64, pieces: &[Duration], losses: &mut LossReport) {
    const TOLERANCE: f64 = 1e-2;
    let notated: f64 = pieces.iter().map(Duration::quarter_length).sum();
    if (notated - quarters).abs() <= TOLERANCE {
        return;
    }
    let is_tuplet = [3.0 / 2.0, 5.0 / 4.0, 7.0 / 4.0].iter().any(|ratio| {
        let normal = quarters * ratio;
        (Duration::from_quarter_length_quantized(normal).quarter_length() - normal).abs()
            <= TOLERANCE
    });
    if is_tuplet {
        losses.note("tuplets, approximated with tied notes");
    }
}

/// Turns sorted `(start_tick, end_tick, key, velocity)` note spans for one
/// track into measures: gaps become rests, simultaneous same-start spans
/// become a chord, and any span too long to notate as a single [`Duration`]
/// becomes a tied run (see [`split_into_tied_durations`]). A measure is cut
/// every time the accumulated tick length reaches the current time
/// signature's length; `time_sig_tl`/`tempo_tl` are consulted at each cut
/// point (i.e. at the start of the new measure) to decide whether that
/// measure needs to record a change. `annotations` are attached to the
/// first produced event (note, chord or rest) still sounding at their tick.
fn build_measures(
    spans: &[(u32, u32, u8, u8)],
    annotations: &Annotations,
    ppq: f64,
    timelines: &mut Timelines<'_>,
    losses: &mut LossReport,
) -> Vec<Measure> {
    let Timelines {
        time_signature: time_sig_tl,
        tempo: tempo_tl,
        key: key_tl,
    } = timelines;
    // Below this many ticks, an overlap or a length difference is played
    // timing rather than notated rhythm (a 64th note).
    let slack = (ppq / 16.0) as u32;
    let mut measures: Vec<Measure> = Vec::new();
    let mut current_events: Vec<Event> = Vec::new();
    let mut cursor: u32 = 0;
    let mut measure_start_tick: u32 = 0;
    let mut accumulated_ticks: u32 = 0;
    let mut measure_number: u32 = 1;
    let mut last_dynamic: Option<Dynamic> = None;
    let mut base_velocity: Option<u8> = None;
    let mut next_chord_symbol = 0;
    let mut next_fermata = 0;

    let mut current_ts = time_sig_tl.current;
    let mut threshold = tick_threshold(current_ts, ppq);
    // Measure 1 always records the starting time signature/tempo, matching
    // the model's own "first measure establishes the initial value"
    // convention (see `scores_core::Measure`'s docs).
    let mut pending_attributes = Some(MeasureAttributes {
        lower_clefs: Vec::new(),
        time_signature: Some(current_ts),
        tempo: Some(tempo_tl.current),
        key_signature: Some(key_tl.current),
        clef: None,
    });

    let mut i = 0;
    while i < spans.len() {
        let start = spans[i].0;
        let mut end = spans[i].1;
        let mut keys = Vec::new();
        let velocity = spans[i].3;
        let mut j = i;
        while j < spans.len() && spans[j].0 == start {
            keys.push(spans[j].2);
            end = end.max(spans[j].1);
            j += 1;
        }
        let shorter = spans[i..j]
            .iter()
            .filter(|span| span.1 + slack < end)
            .count();
        losses.note_n("chord notes of different lengths, lengthened", shorter);
        if start + slack < cursor {
            losses.note("overlapping notes, delayed");
        }

        // (event, notated ticks, start tick)
        let mut produced: Vec<(Event, u32, u32)> = Vec::new();

        if start > cursor {
            let gap_quarters = (start - cursor) as f64 / ppq;
            let mut rest_start = cursor;
            let pieces = split_into_tied_durations(gap_quarters);
            note_tuplet_length(gap_quarters, &pieces, losses);
            for duration in pieces {
                let ticks = event_ticks(duration, ppq);
                produced.push((Event::Rest(Rest::new(duration)), ticks, rest_start));
                rest_start += ticks;
            }
        }

        // An isolated velocity rise of exactly an accent boost is an accent
        // on top of the running level, not a new dynamic.
        let next_velocity = spans.get(j).map(|span| span.3);
        let accent = base_velocity
            .or(next_velocity)
            .and_then(|base| accent_from_boost(velocity as i16 - base as i16))
            .filter(|_| next_velocity != Some(velocity));
        let level = match (&accent, base_velocity.or(next_velocity)) {
            (Some(_), Some(base)) => base,
            _ => {
                base_velocity = Some(velocity);
                velocity
            }
        };
        let mut piece_start = start;

        let span_quarters = (end - start) as f64 / ppq;
        let pieces = split_into_tied_durations(span_quarters);
        note_tuplet_length(span_quarters, &pieces, losses);
        let piece_count = pieces.len();
        for (position, duration) in pieces.into_iter().enumerate() {
            let tie = tie_for_position(position, piece_count);
            // Only the first piece of a tied run carries the dynamic - and
            // only when it actually changed, same as a notated score would.
            let dynamic = if position == 0 {
                let candidate = velocity_to_dynamic(level);
                (last_dynamic.as_ref() != Some(&candidate)).then(|| {
                    last_dynamic = Some(candidate.clone());
                    candidate
                })
            } else {
                None
            };
            let articulations: Vec<_> = accent.iter().filter(|_| position == 0).cloned().collect();
            let ticks = event_ticks(duration, ppq);

            if keys.len() == 1 {
                let mut note = Note::new(
                    Pitch::from_midi_number(keys[0] as i32, false),
                    duration,
                    tie,
                );
                note.dynamic = dynamic;
                note.articulations = articulations;
                produced.push((Event::Note(note), ticks, piece_start));
            } else {
                let mut notes: Vec<Note> = keys
                    .iter()
                    .map(|&key| {
                        Note::new(Pitch::from_midi_number(key as i32, false), duration, tie)
                    })
                    .collect();
                if let Some(first) = notes.first_mut() {
                    first.dynamic = dynamic;
                    first.articulations = articulations;
                }
                produced.push((Event::Chord(notes), ticks, piece_start));
            }
            piece_start += ticks;
        }

        for (mut event, ticks, event_start) in produced {
            let event_end = event_start + ticks;
            while let Some((tick, symbol)) = annotations.chord_symbols.get(next_chord_symbol) {
                if *tick >= event_end {
                    break;
                }
                if event.chord_symbol().is_none() {
                    event.set_chord_symbol(Some(symbol.clone()));
                }
                next_chord_symbol += 1;
            }
            while annotations
                .fermatas
                .get(next_fermata)
                .is_some_and(|&tick| tick < event_end)
            {
                set_fermata(&mut event);
                next_fermata += 1;
            }

            current_events.push(event);
            accumulated_ticks += ticks;
            if accumulated_ticks > threshold {
                losses.note("notes and rests across barlines, not split");
            }
            if accumulated_ticks >= threshold {
                let attributes = pending_attributes.take().unwrap_or_default();
                measures.push(Measure::single_voice(
                    measure_number,
                    attributes,
                    std::mem::take(&mut current_events),
                ));
                measure_number += 1;
                measure_start_tick += accumulated_ticks;
                accumulated_ticks = 0;

                let ts_changed = time_sig_tl.advance_to(measure_start_tick);
                let tempo_changed = tempo_tl.advance_to(measure_start_tick);
                let key_changed = key_tl.advance_to(measure_start_tick);
                if ts_changed {
                    current_ts = time_sig_tl.current;
                    threshold = tick_threshold(current_ts, ppq);
                }
                if ts_changed || tempo_changed || key_changed {
                    pending_attributes = Some(MeasureAttributes {
                        lower_clefs: Vec::new(),
                        time_signature: ts_changed.then_some(current_ts),
                        tempo: tempo_changed.then_some(tempo_tl.current),
                        key_signature: key_changed.then_some(key_tl.current),
                        clef: None,
                    });
                }
            }
        }

        cursor = end;
        i = j;
    }

    if !current_events.is_empty() || measures.is_empty() {
        let attributes = pending_attributes.unwrap_or_default();
        measures.push(Measure::single_voice(
            measure_number,
            attributes,
            current_events,
        ));
    }

    measures
}

fn set_fermata(event: &mut Event) {
    match event {
        Event::Note(note) => note.fermata = true,
        Event::Chord(notes) => notes.iter_mut().for_each(|n| n.fermata = true),
        Event::Rest(rest) => rest.fermata = true,
    }
}

fn tie_for_position(position: usize, total: usize) -> Tie {
    if total <= 1 {
        Tie::None
    } else if position == 0 {
        Tie::Start
    } else if position == total - 1 {
        Tie::Stop
    } else {
        Tie::StartStop
    }
}

/// Decomposes an arbitrary length (in quarter notes) into the fewest
/// plain (non-tuplet), up-to-double-dotted durations that sum to it,
/// greedily taking the largest one that still fits at each step.
fn split_into_tied_durations(mut remaining: f64) -> Vec<Duration> {
    const EPSILON: f64 = 1e-2;
    let mut parts = Vec::new();
    while remaining > EPSILON {
        let duration = largest_duration_leq(remaining);
        remaining -= duration.quarter_length();
        parts.push(duration);
    }
    if parts.is_empty() {
        parts.push(Duration::new(NoteValue::SixtyFourth));
    }
    parts
}

fn largest_duration_leq(target: f64) -> Duration {
    let mut best = Duration::new(NoteValue::SixtyFourth);
    let mut best_length = best.quarter_length();
    for base in NoteValue::COMMON {
        for dots in 0..=2u8 {
            let candidate = Duration::dotted(base, dots);
            let length = candidate.quarter_length();
            if length <= target + 1e-9 && length > best_length {
                best = candidate;
                best_length = length;
            }
        }
    }
    best
}
