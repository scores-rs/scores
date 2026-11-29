//! Standard MIDI file plugin, built on the [`midly`] crate for the actual
//! byte-level format (chunk parsing, variable-length quantities, running
//! status, ...).
//!
//! MIDI carries no notated structure (no bar lines, ties, or written
//! durations - only ticks), so the read/write modules handle that domain
//! mapping themselves; see their module docs for exactly how. Tempo and
//! time-signature changes are read/written wherever they occur in the file
//! (not just at the start), each attached to whichever measure its tick
//! falls at the start of.
//!
//! Since MIDI is a performance format, notation is mostly *rendered* on
//! writing rather than stored, and only partly recoverable on reading:
//!
//! | Feature | Write | Read |
//! |---|---|---|
//! | Dynamics | note velocity (`dynamics`) | velocity bucketed back into a dynamic |
//! | Wedges (hairpins) | linear velocity ramp | no (reads as successive dynamics) |
//! | Articulations | staccato(issimo)/spiccato/portato shorten, accent/marcato boost velocity | accent/marcato only |
//! | Ornaments | trill, mordents, turns, tremolo realized as notes | no |
//! | Fermata | tempo dip + `Marker` | yes (and the dip is undone) |
//! | Grace notes | short notes stolen from the next event | no |
//! | Chord symbols | `Text` meta event | yes |
//! | Lyrics (first verse) | `Lyric` meta event at the note, `-` after a syllable its word goes on from | yes |
//! | Text directions | `Text` meta event at their position | yes (non-chord `Text` in a part's track) |
//! | Rehearsal marks | `Marker` meta event in the conductor track | yes (at the start of their measure) |
//! | Copyright | `Copyright` meta event | yes |
//! | Sustain pedal ([`SpannerKind::Pedal`](scores_core::SpannerKind)) | controller 64 | yes |
//! | Instrument program | `ProgramChange` at the start | yes (the first one) |
//! | Percussion clef | the part goes on channel 10 | yes (a track only on channel 10) |
//! | Key changes | `KeySignature` meta event (first part's keys) | yes |
//! | Several staves | one track per staff | no (one part per track) |
//! | Repeats, 1st/2nd endings, D.C./D.S./Coda/Segno/Fine | unrolled into playback order ([`scores_core::playback_order`]) | no (the unrolled measures) |
//! | Barline style | no | no |
//!
//! The details and exact rules live in the `write`, `read` and
//! `performance` module docs and in [`scores_core::playback_order`].
//!
//! What a conversion drops or approximates is reported, per occurrence,
//! through [`FormatReader::read_reporting`] (later program changes,
//! controllers other than sustain, pitch bend, notes across barlines, ...)
//! and [`FormatWriter::write_reporting`] (extra voices, lyrics past the
//! first verse, subtitles/lyricists/arrangers, slurs, notation only
//! rendered as performance, ...).

mod dynamics;
mod performance;
mod read;
mod write;

use scores_core::{Format, FormatReader, FormatWriter, LossReport, Result, Score};

pub struct MidiFormat;

impl FormatReader for MidiFormat {
    fn read_reporting(&self, data: &[u8], losses: &mut LossReport) -> Result<Score> {
        read::read(data, losses)
    }
}

impl FormatWriter for MidiFormat {
    fn write_reporting(&self, score: &Score, losses: &mut LossReport) -> Result<Vec<u8>> {
        write::write(score, losses)
    }
}

impl Format for MidiFormat {
    fn id(&self) -> &'static str {
        "midi"
    }

    fn name(&self) -> &'static str {
        "Standard MIDI File"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["mid", "midi"]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scores_core::{
        Articulation, ChordSymbol, Clef, Duration, Dynamic, Event, KeySignature, Measure,
        MeasureAttributes, Mode, Navigation, Note, NoteValue, Ornament, Part, Pitch, Rest, Score,
        Step, Tempo, Tie, TimeSignature, Transposition, Wedge,
    };

    fn scale_score() -> Score {
        let notes = [
            (Step::C, 0, 4),
            (Step::D, 0, 4),
            (Step::E, 0, 4),
            (Step::F, 0, 4),
        ];
        let events = notes
            .iter()
            .map(|&(step, alter, octave)| {
                Event::Note(Note::new(
                    Pitch::new(step, alter, octave),
                    Duration::new(NoteValue::Quarter),
                    Tie::None,
                ))
            })
            .collect();

        Score {
            pieces: Vec::new(),
            credits: Default::default(),
            title: Some("Scale".to_string()),
            composer: None,
            parts: vec![Part {
                capo: 0,
                tuning: Vec::new(),
                staves: 1,
                short_name: None,
                id: "P1".to_string(),
                name: Some("Piano".to_string()),
                measures: vec![Measure::single_voice(
                    1,
                    MeasureAttributes {
                        lower_clefs: Vec::new(),
                        time_signature: Some(TimeSignature::new(4, 4)),
                        key_signature: Some(KeySignature {
                            fifths: 0,
                            mode: Mode::Major,
                        }),
                        clef: None,
                        tempo: Some(Tempo { bpm: 120.0 }),
                    },
                    events,
                )],
                instrument: Default::default(),
            }],
        }
    }

    #[test]
    fn writes_a_parseable_midi_file() {
        let bytes = MidiFormat.write(&scale_score()).unwrap();
        assert_eq!(&bytes[0..4], b"MThd");
        midly::Smf::parse(&bytes).expect("midly should parse what we wrote");
    }

    #[test]
    fn round_trips_pitches_and_durations() {
        let original = scale_score();
        let bytes = MidiFormat.write(&original).unwrap();
        let reread = MidiFormat.read(&bytes).unwrap();

        assert_eq!(reread.title, original.title);
        assert_eq!(reread.parts.len(), 1);

        let events = &reread.parts[0].measures[0].voices[0].events;
        assert_eq!(events.len(), 4);
        for (original_event, reread_event) in original.parts[0].measures[0].voices[0]
            .events
            .iter()
            .zip(events)
        {
            let (Event::Note(a), Event::Note(b)) = (original_event, reread_event) else {
                panic!()
            };
            assert_eq!(a.pitch, b.pitch);
            assert_eq!(a.duration.quarter_length(), b.duration.quarter_length());
        }
    }

    #[test]
    fn ties_merge_into_one_sounding_note() {
        let mut score = scale_score();
        score.parts[0].measures[0].voices[0].events = vec![
            Event::Note(Note::new(
                Pitch::new(Step::C, 0, 4),
                Duration::new(NoteValue::Quarter),
                Tie::Start,
            )),
            Event::Note(Note::new(
                Pitch::new(Step::C, 0, 4),
                Duration::new(NoteValue::Quarter),
                Tie::Stop,
            )),
        ];

        let bytes = MidiFormat.write(&score).unwrap();
        let smf = midly::Smf::parse(&bytes).unwrap();
        let part_track = &smf.tracks[1];

        let note_events: Vec<_> = part_track
            .iter()
            .filter(|e| {
                matches!(
                    e.kind,
                    midly::TrackEventKind::Midi {
                        message: midly::MidiMessage::NoteOn { .. }
                            | midly::MidiMessage::NoteOff { .. },
                        ..
                    }
                )
            })
            .collect();
        // One note-on, then one note-off after the combined (half-note) duration - not two separate notes.
        assert_eq!(note_events.len(), 2);
    }

    #[test]
    fn mid_file_tempo_and_time_signature_changes_round_trip() {
        let mut score = scale_score();
        let second_measure = Measure::single_voice(
            2,
            MeasureAttributes {
                lower_clefs: Vec::new(),
                time_signature: Some(TimeSignature::new(3, 4)),
                key_signature: None,
                clef: None,
                tempo: Some(Tempo { bpm: 90.0 }),
            },
            vec![
                Event::Note(Note::new(
                    Pitch::new(Step::G, 0, 4),
                    Duration::new(NoteValue::Quarter),
                    Tie::None,
                )),
                Event::Note(Note::new(
                    Pitch::new(Step::A, 0, 4),
                    Duration::new(NoteValue::Quarter),
                    Tie::None,
                )),
                Event::Note(Note::new(
                    Pitch::new(Step::B, 0, 4),
                    Duration::new(NoteValue::Quarter),
                    Tie::None,
                )),
            ],
        );
        score.parts[0].measures.push(second_measure);

        let bytes = MidiFormat.write(&score).unwrap();
        let reread = MidiFormat.read(&bytes).unwrap();
        let measures = &reread.parts[0].measures;

        assert_eq!(measures.len(), 2);
        // Tempo round-trips through a micros-per-quarter conversion, so
        // compare approximately rather than bit-for-bit.
        assert!((measures[0].attributes.tempo.unwrap().bpm - 120.0).abs() < 0.01);
        assert_eq!(
            measures[0].attributes.time_signature,
            Some(TimeSignature::new(4, 4))
        );

        assert!((measures[1].attributes.tempo.unwrap().bpm - 90.0).abs() < 0.01);
        assert_eq!(
            measures[1].attributes.time_signature,
            Some(TimeSignature::new(3, 4))
        );
        assert_eq!(measures[1].voices[0].events.len(), 3);
        let Event::Note(first) = &measures[1].voices[0].events[0] else {
            panic!()
        };
        assert_eq!(first.pitch.step, Step::G);
    }

    #[test]
    fn dynamics_round_trip_through_velocity_buckets() {
        let mut score = scale_score();
        let mut loud = Note::new(
            Pitch::new(Step::G, 0, 4),
            Duration::new(NoteValue::Quarter),
            Tie::None,
        );
        loud.dynamic = Some(Dynamic::Ff);
        score.parts[0].measures[0].voices[0]
            .events
            .push(Event::Note(loud));

        let bytes = MidiFormat.write(&score).unwrap();
        let reread = MidiFormat.read(&bytes).unwrap();
        let events: Vec<&Event> = reread.parts[0]
            .measures
            .iter()
            .flat_map(|m| m.voices.iter().flat_map(|v| v.events.iter()))
            .collect();

        // The first note picks up a dynamic (f is the default-velocity bucket).
        let Event::Note(first) = events[0] else {
            panic!()
        };
        assert_eq!(first.dynamic, Some(Dynamic::F));

        let Event::Note(last) = events.last().unwrap() else {
            panic!()
        };
        assert_eq!(last.dynamic, Some(Dynamic::Ff));
    }

    fn quarter(step: Step) -> Note {
        Note::new(
            Pitch::new(step, 0, 4),
            Duration::new(NoteValue::Quarter),
            Tie::None,
        )
    }

    #[test]
    fn transposing_part_sounds_at_concert_pitch() {
        let mut score = scale_score();
        // A B-flat clarinet in written D major: C4 sounds B-flat 3.
        score.parts[0].instrument.transposition = Transposition {
            diatonic: -1,
            chromatic: -2,
        };
        score.parts[0].measures[0].attributes.key_signature = Some(KeySignature {
            fifths: 2,
            mode: Mode::Major,
        });
        let keys: Vec<u8> = written_notes(&score).iter().map(|n| n.2).collect();
        assert_eq!(keys, [58, 60, 62, 63]);

        let bytes = MidiFormat.write(&score).unwrap();
        let smf = midly::Smf::parse(&bytes).unwrap();
        let key = smf.tracks[0].iter().find_map(|e| match e.kind {
            midly::TrackEventKind::Meta(midly::MetaMessage::KeySignature(fifths, minor)) => {
                Some((fifths, minor))
            }
            _ => None,
        });
        assert_eq!(key, Some((0, false)), "D major written sounds C major");
    }

    /// `(on tick, off tick, key, velocity)` of every note in a track.
    fn sounding_notes(track: &[midly::TrackEvent]) -> Vec<(u32, u32, u8, u8)> {
        let mut tick = 0;
        let mut open: Vec<(u32, u8, u8)> = Vec::new();
        let mut notes = Vec::new();
        for event in track {
            tick += u32::from(event.delta);
            match event.kind {
                midly::TrackEventKind::Midi {
                    message: midly::MidiMessage::NoteOn { key, vel },
                    ..
                } if vel > 0 => open.push((tick, key.as_int(), vel.as_int())),
                midly::TrackEventKind::Midi {
                    message: midly::MidiMessage::NoteOff { key, .. },
                    ..
                } => {
                    let index = open.iter().position(|o| o.1 == key.as_int()).unwrap();
                    let (on, key, vel) = open.remove(index);
                    notes.push((on, tick, key, vel));
                }
                _ => {}
            }
        }
        notes.sort();
        notes
    }

    fn written_notes(score: &Score) -> Vec<(u32, u32, u8, u8)> {
        let bytes = MidiFormat.write(score).unwrap();
        let smf = midly::Smf::parse(&bytes).unwrap();
        sounding_notes(&smf.tracks[1])
    }

    fn all_events(score: &Score) -> Vec<Event> {
        score.parts[0]
            .measures
            .iter()
            .flat_map(|m| m.voices[0].events.clone())
            .collect()
    }

    #[test]
    fn repeats_are_unrolled() {
        let mut score = scale_score();
        let mut second = score.parts[0].measures[0].clone();
        second.number = 2;
        second.attributes = MeasureAttributes::default();
        score.parts[0].measures[0].barline.repeat_end = Some(2);
        second.navigation = vec![Navigation::Fine];
        score.parts[0].measures.push(second);

        let reread = MidiFormat.read(&MidiFormat.write(&score).unwrap()).unwrap();
        // The repeated first measure is played twice, then the second.
        assert_eq!(reread.parts[0].measures.len(), 3);
        // Structure is realized, not re-read as structure.
        assert!(
            reread.parts[0]
                .measures
                .iter()
                .all(|m| m.navigation.is_empty() && m.barline.repeat_end.is_none())
        );
    }

    #[test]
    fn da_capo_al_fine_is_followed() {
        let mut score = scale_score();
        let measure = score.parts[0].measures[0].clone();
        score.parts[0].measures[0].navigation = vec![Navigation::Fine];
        let mut second = measure.clone();
        second.attributes = MeasureAttributes::default();
        second.navigation = vec![Navigation::DaCapoAlFine];
        score.parts[0].measures.push(second);
        // Measure 1, measure 2, back to measure 1 and stop at Fine.
        assert_eq!(written_notes(&score).len(), 12);
    }

    #[test]
    fn staccato_shortens_without_moving_later_notes() {
        let mut score = scale_score();
        let Event::Note(first) = &mut score.parts[0].measures[0].voices[0].events[0] else {
            panic!()
        };
        first.articulations.push(Articulation::Staccato);
        let notes = written_notes(&score);
        assert_eq!((notes[0].0, notes[0].1), (0, 240));
        assert_eq!(notes[1].0, 480);
    }

    #[test]
    fn accent_round_trips_without_a_dynamic_change() {
        let mut score = scale_score();
        let Event::Note(second) = &mut score.parts[0].measures[0].voices[0].events[1] else {
            panic!()
        };
        second.articulations.push(Articulation::Accent);
        let notes = written_notes(&score);
        assert_eq!(notes[1].3, notes[0].3 + 20);

        let reread = MidiFormat.read(&MidiFormat.write(&score).unwrap()).unwrap();
        let events = all_events(&reread);
        let Event::Note(accented) = &events[1] else {
            panic!()
        };
        assert_eq!(accented.articulations, vec![Articulation::Accent]);
        assert_eq!(accented.dynamic, None);
        let Event::Note(after) = &events[2] else {
            panic!()
        };
        assert_eq!(after.dynamic, None);
    }

    #[test]
    fn fermata_dips_tempo_and_round_trips() {
        let mut score = scale_score();
        let Event::Note(second) = &mut score.parts[0].measures[0].voices[0].events[1] else {
            panic!()
        };
        second.fermata = true;

        let bytes = MidiFormat.write(&score).unwrap();
        let smf = midly::Smf::parse(&bytes).unwrap();
        let mut tick = 0;
        let mut tempos = Vec::new();
        for event in &smf.tracks[0] {
            tick += u32::from(event.delta);
            if let midly::TrackEventKind::Meta(midly::MetaMessage::Tempo(micros)) = event.kind {
                tempos.push((tick, micros.as_int()));
            }
        }
        assert_eq!(tempos, vec![(0, 500_000), (480, 1_000_000), (960, 500_000)]);
        // The note timeline itself is untouched.
        assert_eq!(sounding_notes(&smf.tracks[1])[2].0, 960);

        let reread = MidiFormat.read(&bytes).unwrap();
        let events = all_events(&reread);
        let Event::Note(held) = &events[1] else {
            panic!()
        };
        assert!(held.fermata);
        let measure = &reread.parts[0].measures[0];
        assert!((measure.attributes.tempo.unwrap().bpm - 120.0).abs() < 0.01);
    }

    #[test]
    fn grace_notes_steal_time_from_the_following_note() {
        let mut score = scale_score();
        let mut grace = Note::new(
            Pitch::new(Step::B, 0, 3),
            Duration::new(NoteValue::Eighth),
            Tie::None,
        );
        grace.grace = true;
        score.parts[0].measures[0].voices[0]
            .events
            .insert(1, Event::Note(grace));

        let notes = written_notes(&score);
        assert_eq!(notes.len(), 5);
        // The grace plays at the principal's beat, the principal is delayed
        // but still ends on time, and later notes aren't shifted.
        assert_eq!((notes[1].0, notes[1].1, notes[1].2), (480, 540, 59));
        assert_eq!((notes[2].0, notes[2].1), (540, 960));
        assert_eq!(notes[3].0, 960);
    }

    #[test]
    fn chord_symbols_round_trip_as_text_events() {
        let mut score = scale_score();
        let events = &mut score.parts[0].measures[0].voices[0].events;
        events[0].set_chord_symbol(ChordSymbol::parse("Cmaj7"));
        events[2] = Event::Rest(Rest::new(Duration::new(NoteValue::Quarter)));
        events[2].set_chord_symbol(ChordSymbol::parse("F#m7b5/E"));

        let reread = MidiFormat.read(&MidiFormat.write(&score).unwrap()).unwrap();
        let events = all_events(&reread);
        assert_eq!(
            events[0].chord_symbol(),
            ChordSymbol::parse("Cmaj7").as_ref()
        );
        assert_eq!(events[1].chord_symbol(), None);
        assert!(matches!(events[2], Event::Rest(_)));
        assert_eq!(
            events[2].chord_symbol(),
            ChordSymbol::parse("F#m7b5/E").as_ref()
        );
    }

    #[test]
    fn crescendo_ramps_velocity_to_the_target_dynamic() {
        let mut score = scale_score();
        let events = &mut score.parts[0].measures[0].voices[0].events;
        let mut start = quarter(Step::C);
        start.dynamic = Some(Dynamic::P);
        start.wedge = Some(Wedge::CrescendoStart);
        events[0] = Event::Note(start);
        let mut stop = quarter(Step::F);
        stop.wedge = Some(Wedge::Stop);
        stop.dynamic = Some(Dynamic::F);
        events[3] = Event::Note(stop);

        let velocities: Vec<u8> = written_notes(&score).iter().map(|n| n.3).collect();
        assert_eq!(velocities, vec![40, 56, 72, 88]);
    }

    #[test]
    fn trill_is_realized_as_alternating_notes() {
        let mut score = scale_score();
        let Event::Note(first) = &mut score.parts[0].measures[0].voices[0].events[0] else {
            panic!()
        };
        first.ornaments.push(Ornament::TrillMark);
        let notes = written_notes(&score);
        let trill: Vec<u8> = notes
            .iter()
            .take_while(|n| n.0 < 480)
            .map(|n| n.2)
            .collect();
        assert_eq!(trill, vec![60, 62, 60, 62, 60, 62, 60, 62]);
        assert_eq!(notes[8].0, 480);
    }

    #[test]
    fn a_simple_score_loses_nothing_either_way() {
        let mut losses = LossReport::new();
        let bytes = MidiFormat
            .write_reporting(&scale_score(), &mut losses)
            .unwrap();
        assert!(losses.is_empty(), "{losses}");
        MidiFormat.read_reporting(&bytes, &mut losses).unwrap();
        assert!(losses.is_empty(), "{losses}");
    }

    /// A one-track file at 480 ticks per quarter from `(delta, kind)` pairs.
    fn smf_bytes(events: Vec<(u32, midly::TrackEventKind<'static>)>) -> Vec<u8> {
        let mut track: Vec<midly::TrackEvent> = events
            .into_iter()
            .map(|(delta, kind)| midly::TrackEvent {
                delta: delta.into(),
                kind,
            })
            .collect();
        track.push(midly::TrackEvent {
            delta: 0.into(),
            kind: midly::TrackEventKind::Meta(midly::MetaMessage::EndOfTrack),
        });
        let smf = midly::Smf {
            header: midly::Header::new(
                midly::Format::SingleTrack,
                midly::Timing::Metrical(480.into()),
            ),
            tracks: vec![track],
        };
        let mut bytes = Vec::new();
        smf.write_std(&mut bytes).unwrap();
        bytes
    }

    fn midi(channel: u8, message: midly::MidiMessage) -> midly::TrackEventKind<'static> {
        midly::TrackEventKind::Midi {
            channel: channel.into(),
            message,
        }
    }

    fn on(key: u8) -> midly::MidiMessage {
        midly::MidiMessage::NoteOn {
            key: key.into(),
            vel: 80.into(),
        }
    }

    fn off(key: u8) -> midly::MidiMessage {
        midly::MidiMessage::NoteOff {
            key: key.into(),
            vel: 0.into(),
        }
    }

    #[test]
    fn reports_what_reading_drops() {
        use midly::{MetaMessage, MidiMessage, TrackEventKind};
        let sustain = |value: u8| MidiMessage::Controller {
            controller: 64.into(),
            value: value.into(),
        };
        let key = |fifths| TrackEventKind::Meta(MetaMessage::KeySignature(fifths, false));
        let bytes = smf_bytes(vec![
            (0, key(0)),
            (
                0,
                TrackEventKind::Meta(MetaMessage::Copyright(b"(c) Someone")),
            ),
            (
                0,
                midi(0, MidiMessage::ProgramChange { program: 40.into() }),
            ),
            (0, midi(0, sustain(127))),
            (0, TrackEventKind::Meta(MetaMessage::Lyric(b"la"))),
            (0, midi(0, on(60))),
            (480, midi(0, off(60))),
            (0, midi(0, sustain(0))),
            (0, TrackEventKind::Meta(MetaMessage::Lyric(b"la"))),
            (0, midi(0, on(62))),
            (
                240,
                midi(
                    0,
                    MidiMessage::PitchBend {
                        bend: midly::PitchBend::from_int(1000),
                    },
                ),
            ),
            (240, midi(0, off(62))),
            (
                0,
                midi(
                    0,
                    MidiMessage::PitchBend {
                        bend: midly::PitchBend::from_int(0),
                    },
                ),
            ),
            // A half note from beat 4 runs over the barline.
            (480, midi(0, on(64))),
            (960, midi(0, off(64))),
            (0, key(2)),
            (0, midi(9, on(36))),
            (480, midi(9, off(36))),
            // A note never released.
            (0, midi(0, on(67))),
        ]);
        let mut losses = LossReport::new();
        let score = MidiFormat.read_reporting(&bytes, &mut losses).unwrap();
        // Copyright, program, sustain pedal, lyrics and the key change at a
        // barline are read now.
        assert_eq!(score.credits.copyright.as_deref(), Some("(c) Someone"));
        assert_eq!(score.parts[0].instrument.midi_program, Some(40));
        assert_eq!(
            score.parts[0].measures[1].attributes.key_signature,
            Some(KeySignature {
                fifths: 2,
                mode: Mode::Major
            })
        );
        for name in [
            "copyright notices",
            "MIDI programs",
            "pedal marks",
            "lyrics",
        ] {
            assert_eq!(losses.get(name), 0, "{name}: {losses}");
        }
        assert_eq!(losses.get("pitch bends"), 1, "{losses}");
        assert_eq!(
            losses.get("percussion notes, read as pitches"),
            1,
            "{losses}"
        );
        assert_eq!(
            losses.get("MIDI channels merged into one part"),
            1,
            "{losses}"
        );
        assert_eq!(losses.get("notes without an end, dropped"), 1, "{losses}");
        assert_eq!(
            losses.get("notes and rests across barlines, not split"),
            1,
            "{losses}"
        );
    }

    #[test]
    fn triplets_and_overlaps_are_reported() {
        // Three triplet eighths, then two notes overlapping by an eighth.
        let bytes = smf_bytes(vec![
            (0, midi(0, on(60))),
            (160, midi(0, off(60))),
            (0, midi(0, on(62))),
            (160, midi(0, off(62))),
            (0, midi(0, on(64))),
            (160, midi(0, off(64))),
            (0, midi(0, on(65))),
            (240, midi(0, on(67))),
            (240, midi(0, off(65))),
            (240, midi(0, off(67))),
        ]);
        let mut losses = LossReport::new();
        MidiFormat.read_reporting(&bytes, &mut losses).unwrap();
        assert_eq!(
            losses.get("tuplets, approximated with tied notes"),
            3,
            "{losses}"
        );
        assert_eq!(losses.get("overlapping notes, delayed"), 1, "{losses}");
    }

    #[test]
    fn reports_what_writing_drops() {
        let mut score = scale_score();
        score.composer = Some("Someone".into());
        score.parts[0].instrument.midi_program = Some(40);
        let events = &mut score.parts[0].measures[0].voices[0].events;
        let Event::Note(first) = &mut events[0] else {
            panic!()
        };
        first.slur = scores_core::Slur::Start;
        first.articulations.push(Articulation::Staccato);
        first.dynamic = Some(Dynamic::Sfz);
        let Event::Note(second) = &mut events[1] else {
            panic!()
        };
        second.ornaments.push(Ornament::TrillMark);
        second.wedge = Some(Wedge::CrescendoStart);
        let mut grace = quarter(Step::B);
        grace.grace = true;
        events.insert(0, Event::Note(grace));

        let mut second_measure = score.parts[0].measures[0].clone();
        second_measure.number = 2;
        second_measure.attributes = MeasureAttributes {
            key_signature: Some(KeySignature {
                fifths: 1,
                mode: Mode::Major,
            }),
            ..Default::default()
        };
        second_measure.barline.repeat_end = Some(2);
        second_measure.voices.push(scores_core::Voice {
            staff: 0,
            number: 2,
            events: vec![Event::Note(quarter(Step::G))],
        });
        score.parts[0].measures.push(second_measure);

        let mut losses = LossReport::new();
        MidiFormat.write_reporting(&score, &mut losses).unwrap();
        assert_eq!(losses.get("composers"), 1, "{losses}");
        assert_eq!(losses.get("MIDI programs"), 0, "{losses}");
        assert_eq!(losses.get("slurs"), 2, "{losses}");
        assert_eq!(
            losses.get("articulations, played as shorter notes"),
            2,
            "{losses}"
        );
        assert_eq!(losses.get("dynamics, approximated"), 2, "{losses}");
        assert_eq!(losses.get("ornaments, played as notes"), 2, "{losses}");
        assert_eq!(
            losses.get("hairpins, played as velocity changes"),
            2,
            "{losses}"
        );
        assert_eq!(
            losses.get("grace notes, played as short notes"),
            2,
            "{losses}"
        );
        assert_eq!(losses.get("key changes"), 0, "{losses}");
        assert_eq!(losses.get("repeats, written out"), 1, "{losses}");
        assert_eq!(losses.get("extra voices"), 1, "{losses}");
    }

    fn round_trip(score: &Score) -> (Score, LossReport, LossReport) {
        let mut written = LossReport::new();
        let bytes = MidiFormat.write_reporting(score, &mut written).unwrap();
        let mut read = LossReport::new();
        let back = MidiFormat.read_reporting(&bytes, &mut read).unwrap();
        (back, written, read)
    }

    fn first_notes(score: &Score) -> Vec<Note> {
        all_events(score)
            .iter()
            .filter_map(|e| e.notes().first().cloned())
            .collect()
    }

    #[test]
    fn lyrics_round_trip_as_lyric_events() {
        use scores_core::{Lyric, Syllabic};
        let mut score = scale_score();
        let syllables = [
            ("Hel", Syllabic::Begin),
            ("lo", Syllabic::End),
            ("dear", Syllabic::Single),
        ];
        let events = &mut score.parts[0].measures[0].voices[0].events;
        for (event, (text, syllabic)) in events.iter_mut().zip(syllables) {
            event.notes_mut()[0].lyrics.push(Lyric {
                syllabic,
                ..Lyric::new(1, text)
            });
        }
        events[3].notes_mut()[0].lyrics.push(Lyric::new(2, "lost"));
        let (back, written, read) = round_trip(&score);
        assert_eq!(written.get("lyrics"), 1, "{written}");
        assert!(read.is_empty(), "{read}");
        let lyrics: Vec<_> = first_notes(&back)
            .iter()
            .map(|n| n.lyrics.first().map(|l| (l.text.clone(), l.syllabic)))
            .collect();
        assert_eq!(
            lyrics,
            vec![
                Some(("Hel".into(), Syllabic::Begin)),
                Some(("lo".into(), Syllabic::End)),
                Some(("dear".into(), Syllabic::Single)),
                None,
            ]
        );
    }

    #[test]
    fn texts_marks_and_copyright_round_trip() {
        use scores_core::{Direction, Placement};
        let mut score = scale_score();
        score.credits.copyright = Some("(c) 2026".into());
        score.credits.subtitle = Some("lost".into());
        let mut second = score.parts[0].measures[0].clone();
        second.number = 2;
        second.attributes = MeasureAttributes::default();
        second.rehearsal_mark = Some("A".into());
        second.directions.push(Direction {
            position: 1.0,
            text: "dolce".into(),
            placement: Placement::Above,
            staff: 0,
        });
        score.parts[0].measures.push(second);
        let (back, written, read) = round_trip(&score);
        assert_eq!(written.get("subtitles"), 1, "{written}");
        assert_eq!(written.get("rehearsal marks"), 0, "{written}");
        assert_eq!(written.get("text directions"), 0, "{written}");
        assert!(read.is_empty(), "{read}");
        assert_eq!(back.credits.copyright.as_deref(), Some("(c) 2026"));
        let measure = &back.parts[0].measures[1];
        assert_eq!(measure.rehearsal_mark.as_deref(), Some("A"));
        assert_eq!(measure.directions.len(), 1);
        assert_eq!(measure.directions[0].text, "dolce");
        assert_eq!(measure.directions[0].position, 1.0);
        assert!(back.parts[0].measures[0].rehearsal_mark.is_none());
    }

    #[test]
    fn sustain_pedal_round_trips_as_controller_64() {
        use scores_core::{SpanEdge, Spanner, SpannerKind};
        let pedal = SpannerKind::Pedal { line: false };
        let mut score = scale_score();
        let events = &mut score.parts[0].measures[0].voices[0].events;
        // Pressed on C, changed on E, released after F.
        events[0].notes_mut()[0]
            .spanners
            .push(Spanner::start(pedal.clone()));
        // The change's marks in either order.
        events[2].notes_mut()[0].spanners =
            vec![Spanner::start(pedal.clone()), Spanner::stop(pedal.clone())];
        events[3].notes_mut()[0]
            .spanners
            .push(Spanner::stop(pedal.clone()));
        let (back, written, read) = round_trip(&score);
        assert!(written.is_empty(), "{written}");
        assert!(read.is_empty(), "{read}");
        let edges: Vec<Vec<SpanEdge>> = first_notes(&back)
            .iter()
            .map(|n| n.spanners.iter().map(|s| s.edge).collect())
            .collect();
        assert_eq!(
            edges,
            vec![
                vec![SpanEdge::Start],
                vec![],
                vec![SpanEdge::Stop, SpanEdge::Start],
                vec![SpanEdge::Stop],
            ]
        );
    }

    #[test]
    fn programs_percussion_and_key_changes_round_trip() {
        let mut score = scale_score();
        score.parts[0].instrument.midi_program = Some(40);
        let mut second = score.parts[0].measures[0].clone();
        second.number = 2;
        second.attributes = MeasureAttributes {
            key_signature: Some(KeySignature {
                fifths: -3,
                mode: Mode::Minor,
            }),
            ..Default::default()
        };
        score.parts[0].measures.push(second);
        let mut drums = score.parts[0].clone();
        drums.id = "P2".into();
        drums.instrument.midi_program = None;
        drums.measures[0].attributes.clef = Some(Clef::Percussion);
        score.parts.push(drums);

        let mut written = LossReport::new();
        let bytes = MidiFormat.write_reporting(&score, &mut written).unwrap();
        assert!(written.is_empty(), "{written}");
        let smf = midly::Smf::parse(&bytes).unwrap();
        let channels: Vec<u8> = smf.tracks[1..]
            .iter()
            .map(|track| {
                track
                    .iter()
                    .find_map(|e| match e.kind {
                        midly::TrackEventKind::Midi { channel, .. } => Some(u8::from(channel)),
                        _ => None,
                    })
                    .unwrap()
            })
            .collect();
        assert_eq!(channels, vec![0, 9]);

        let back = MidiFormat.read(&bytes).unwrap();
        assert_eq!(back.parts[0].instrument.midi_program, Some(40));
        assert_eq!(
            back.parts[1].measures[0].attributes.clef,
            Some(Clef::Percussion)
        );
        assert_eq!(
            back.parts[0].measures[1].attributes.key_signature,
            Some(KeySignature {
                fifths: -3,
                mode: Mode::Minor,
            })
        );
    }

    #[test]
    fn multi_staff_parts_become_one_track_per_staff() {
        let mut score = scale_score();
        let part = &mut score.parts[0];
        part.staves = 2;
        part.measures[0].voices.push(scores_core::Voice {
            number: 2,
            staff: 1,
            events: vec![Event::Note(Note::new(
                Pitch::new(Step::C, 0, 3),
                Duration::new(NoteValue::Whole),
                Tie::None,
            ))],
        });
        let (back, written, _) = round_trip(&score);
        assert_eq!(
            written.get("multi-staff parts (written as one part per staff)"),
            1,
            "{written}"
        );
        assert_eq!(written.get("extra voices"), 0, "{written}");
        assert_eq!(back.parts.len(), 2);
    }
}
