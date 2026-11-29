//! RTTTL (Ring Tone Text Transfer Language) plugin, on top of the [`rtttl`]
//! crate for the actual grammar (note letters, sharps, dot/double-dot and
//! the triplet `&` modifier, default-parameter inheritance).
//!
//! RTTTL is a monophonic, bar-line-free format with no key/time signature
//! and no metadata beyond a  short name, so reading always produces a
//! single [`scores_core::Part`] with a single [`scores_core::Measure`]
//! holding every event, and writing only ever uses the *first* part of the
//! score (any others are dropped) and only the first note of a chord, at
//! sounding pitch if the part is a transposing one.
//! `rtttl` only supports reading, so writing is hand-rolled here.
//!
//! RTTTL has no syntax for dynamics, articulations, ornaments, fermatas,
//! chord symbols, barlines, repeats/endings or navigation marks, so none of
//! those are ever produced on read. On write, repeats, endings and
//! D.C./D.S./Coda/Fine jumps are unrolled into playback order (a ringtone is
//! a performance), and everything else is dropped - grace notes included,
//! since RTTTL has no way to write a tone that takes no time.
//!
//! `rtttl::parse` resolves each tone straight to `(frequency, wall-clock
//! duration)`, discarding the note letter/octave and the beats-per-minute
//! used to compute that duration; both are recovered here (frequency via
//! the standard equal-tempered formula, corrected for the crate's
//! frequencies being an octave high; BPM by re-reading the `b=` default
//! parameter directly, since the crate never exposes it). The octave digit
//! is the scientific octave: `a5` is 880 Hz.
//!
//! The `b=` tempo (a quarter note's beats per minute) is read into the
//! first measure's [`scores_core::Tempo`] when the file gives one, and
//! written from the first measure's tempo (rounded into the 25-900 the
//! `rtttl` crate reads; 120 if there is none). Cue notes are never played,
//! so they're written as rests.
//!
//! Text the model holds beside the notes (lyrics, credits, directions,
//! rehearsal marks) and further pieces have no place in a ringtone and are
//! reported; purely visual notation (clefs, beams, lines, technical marks)
//! is not, since a ringtone sounds the same without it.
//!
//! What a conversion drops or approximates (triplets on read; tempo
//! changes, chords, extra parts and voices, ties and markings on write) is
//! reported through [`FormatReader::read_reporting`] and
//! [`FormatWriter::write_reporting`].

mod read;
mod write;

use scores_core::{Format, FormatReader, FormatWriter, LossReport, Result, Score};

pub struct RtttlFormat;

impl FormatReader for RtttlFormat {
    fn read_reporting(&self, data: &[u8], losses: &mut LossReport) -> Result<Score> {
        read::read(data, losses)
    }
}

impl FormatWriter for RtttlFormat {
    fn write_reporting(&self, score: &Score, losses: &mut LossReport) -> Result<Vec<u8>> {
        write::write(score, losses)
    }
}

impl Format for RtttlFormat {
    fn id(&self) -> &'static str {
        "rtttl"
    }

    fn name(&self) -> &'static str {
        "RTTTL"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["rtttl", "txt"]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scores_core::{Duration, Event, Measure, Note, NoteValue, Part, Pitch, Score, Step, Tie};

    const FIFTH: &str = "fifth:d=4,o=5,b=63:8p,8g5,8g5,8g5,2d#5";

    #[test]
    fn reads_a_simple_ringtone() {
        let score = RtttlFormat.read(FIFTH.as_bytes()).unwrap();
        assert_eq!(score.title.as_deref(), Some("fifth"));
        assert_eq!(score.parts.len(), 1);

        let events = &score.parts[0].measures[0].voices[0].events;
        assert_eq!(events.len(), 5);
        let Event::Rest(rest) = &events[0] else {
            panic!("expected a rest")
        };
        assert_eq!(rest.duration.base, NoteValue::Eighth);

        let Event::Note(note) = &events[1] else {
            panic!("expected a note")
        };
        assert_eq!(note.pitch.step, Step::G);
        assert_eq!(note.pitch.octave, 5);

        let Event::Note(last) = &events[4] else {
            panic!("expected a note")
        };
        assert_eq!(last.duration.base, NoteValue::Half);
    }

    #[test]
    fn transposing_part_is_written_at_sounding_pitch() {
        let mut score = RtttlFormat.read(FIFTH.as_bytes()).unwrap();
        score.parts[0].instrument.transposition = scores_core::Transposition::from_chromatic(-2);
        let written = String::from_utf8(RtttlFormat.write(&score).unwrap()).unwrap();
        assert!(written.ends_with(":8p,8f5,8f5,8f5,2c#5"), "{written}");
    }

    #[test]
    fn round_trips_through_write_and_read() {
        let original = RtttlFormat.read(FIFTH.as_bytes()).unwrap();
        let written = RtttlFormat.write(&original).unwrap();
        let reread = RtttlFormat.read(&written).unwrap();

        let a = &original.parts[0].measures[0].voices[0].events;
        let b = &reread.parts[0].measures[0].voices[0].events;
        assert_eq!(a.len(), b.len());
        for (x, y) in a.iter().zip(b) {
            match (x, y) {
                (Event::Note(x), Event::Note(y)) => {
                    assert_eq!(x.pitch, y.pitch);
                    assert_eq!(x.duration.quarter_length(), y.duration.quarter_length());
                }
                (Event::Rest(x), Event::Rest(y)) => {
                    assert_eq!(x.duration.quarter_length(), y.duration.quarter_length())
                }
                _ => panic!("event kind mismatch"),
            }
        }
    }

    #[test]
    fn flat_pitches_are_respelled_as_sharps_when_writing() {
        let score = Score {
            pieces: Vec::new(),
            credits: Default::default(),
            title: Some("flats".to_string()),
            composer: None,
            parts: vec![Part {
                capo: 0,
                tuning: Vec::new(),
                staves: 1,
                short_name: None,
                id: "P1".to_string(),
                name: None,
                measures: vec![Measure::single_voice(
                    1,
                    Default::default(),
                    vec![Event::Note(Note::new(
                        Pitch::new(Step::E, -1, 5),
                        Duration::new(NoteValue::Quarter),
                        Tie::None,
                    ))],
                )],
                instrument: Default::default(),
            }],
        };

        let bytes = RtttlFormat.write(&score).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains("4d#5"), "expected a respelled D# in {text}");
    }

    #[test]
    fn grace_notes_are_dropped_when_writing() {
        let mut grace = Note::new(
            Pitch::new(Step::D, 0, 5),
            Duration::new(NoteValue::Eighth),
            Tie::None,
        );
        grace.grace = true;
        let main = Note::new(
            Pitch::new(Step::C, 0, 5),
            Duration::new(NoteValue::Quarter),
            Tie::None,
        );
        let score = Score {
            pieces: Vec::new(),
            credits: Default::default(),
            title: Some("grace".to_string()),
            composer: None,
            parts: vec![Part {
                capo: 0,
                tuning: Vec::new(),
                staves: 1,
                short_name: None,
                id: "P1".to_string(),
                name: None,
                measures: vec![Measure::single_voice(
                    1,
                    Default::default(),
                    vec![Event::Note(grace), Event::Note(main)],
                )],
                instrument: Default::default(),
            }],
        };

        let text = String::from_utf8(RtttlFormat.write(&score).unwrap()).unwrap();
        assert!(
            text.ends_with(":4c5"),
            "expected only the main note in {text}"
        );
    }

    #[test]
    fn repeats_are_unrolled_when_writing() {
        let note = |step| {
            Event::Note(Note::new(
                Pitch::new(step, 0, 5),
                Duration::new(NoteValue::Quarter),
                Tie::None,
            ))
        };
        let mut first = Measure::single_voice(1, Default::default(), vec![note(Step::C)]);
        first.barline.repeat_end = Some(2);
        let second = Measure::single_voice(2, Default::default(), vec![note(Step::D)]);
        let score = Score {
            pieces: Vec::new(),
            credits: Default::default(),
            title: Some("repeat".to_string()),
            composer: None,
            parts: vec![Part {
                capo: 0,
                tuning: Vec::new(),
                staves: 1,
                short_name: None,
                id: "P1".to_string(),
                name: None,
                measures: vec![first, second],
                instrument: Default::default(),
            }],
        };

        let text = String::from_utf8(RtttlFormat.write(&score).unwrap()).unwrap();
        assert!(text.ends_with(":4c5,4c5,4d5"), "expected C C D in {text}");
    }

    fn one_part(measures: Vec<Measure>) -> Score {
        Score {
            pieces: Vec::new(),
            credits: Default::default(),
            title: Some("melody".to_string()),
            composer: None,
            parts: vec![Part {
                capo: 0,
                tuning: Vec::new(),
                staves: 1,
                short_name: None,
                id: "P1".to_string(),
                name: None,
                measures,
                instrument: Default::default(),
            }],
        }
    }

    fn quarter(step: Step) -> Note {
        Note::new(
            Pitch::new(step, 0, 5),
            Duration::new(NoteValue::Quarter),
            Tie::None,
        )
    }

    #[test]
    fn plain_ringtone_loses_nothing_either_way() {
        let mut losses = LossReport::new();
        let score = RtttlFormat
            .read_reporting(b"plain:d=4,o=5:8p,8g,8g,8g,2d#,1c6.", &mut losses)
            .unwrap();
        assert!(losses.is_empty(), "{losses}");

        let mut losses = LossReport::new();
        RtttlFormat.write_reporting(&score, &mut losses).unwrap();
        assert!(losses.is_empty(), "{losses}");
    }

    #[test]
    fn reports_tempo_and_triplets_on_read() {
        let mut losses = LossReport::new();
        RtttlFormat
            .read_reporting(b"trip:d=8,o=5,b=90:c&,d&,e&,4f", &mut losses)
            .unwrap();
        assert_eq!(losses.get("triplets, read as dotted notes"), 3, "{losses}");
    }

    #[test]
    fn tempo_round_trips() {
        let score = RtttlFormat.read(FIFTH.as_bytes()).unwrap();
        let tempo = score.parts[0].measures[0].attributes.tempo;
        assert_eq!(tempo.map(|t| t.bpm), Some(63.0));
        let written = String::from_utf8(RtttlFormat.write(&score).unwrap()).unwrap();
        assert!(written.starts_with("fifth:d=4,o=5,b=63:"), "{written}");

        let score = RtttlFormat.read(b"none:d=4,o=5:c").unwrap();
        assert_eq!(score.parts[0].measures[0].attributes.tempo, None);
        let written = String::from_utf8(RtttlFormat.write(&score).unwrap()).unwrap();
        assert!(written.contains("b=120:"), "{written}");
    }

    #[test]
    fn cue_notes_are_written_as_rests_and_texts_reported() {
        let mut cue = quarter(Step::C);
        cue.cue = true;
        cue.lyrics.push(scores_core::Lyric::new(1, "la"));
        let mut measure = Measure::single_voice(
            1,
            scores_core::MeasureAttributes {
                tempo: Some(scores_core::Tempo { bpm: 1000.0 }),
                ..Default::default()
            },
            vec![Event::Note(cue), Event::Note(quarter(Step::D))],
        );
        measure.rehearsal_mark = Some("A".into());
        let mut score = one_part(vec![measure]);
        score.credits.subtitle = Some("sub".into());
        let mut losses = LossReport::new();
        let written =
            String::from_utf8(RtttlFormat.write_reporting(&score, &mut losses).unwrap()).unwrap();
        assert!(written.ends_with("b=900:4p,4d5"), "{written}");
        assert_eq!(losses.get("tempo marks, rounded"), 1, "{losses}");
        assert_eq!(losses.get("rehearsal marks"), 1, "{losses}");
        assert_eq!(losses.get("subtitles"), 1, "{losses}");
        // The cue note isn't sung either, but its lyric is still counted.
        assert_eq!(losses.get("lyrics"), 1, "{losses}");
    }

    #[test]
    fn reports_what_a_ringtone_cannot_hold_on_write() {
        let mut slurred = quarter(Step::C);
        slurred.slur = scores_core::Slur::Start;
        slurred.dynamic = Some(scores_core::Dynamic::F);
        slurred.articulations = vec![scores_core::Articulation::Staccato];
        let mut grace = quarter(Step::D);
        grace.grace = true;
        let attributes = scores_core::MeasureAttributes {
            tempo: Some(scores_core::Tempo { bpm: 90.0 }),
            ..Default::default()
        };
        let mut first = Measure::single_voice(
            1,
            attributes,
            vec![
                Event::Note(slurred),
                Event::Note(grace),
                Event::Chord(vec![quarter(Step::E), quarter(Step::G)]),
            ],
        );
        first.voices.push(scores_core::Voice {
            staff: 0,
            number: 2,
            events: vec![Event::Note(quarter(Step::A))],
        });
        let mut score = one_part(vec![first]);
        score.parts.push(score.parts[0].clone());

        score.parts[0].measures[0].attributes.tempo = Some(scores_core::Tempo { bpm: 90.5 });
        let mut second = Measure::single_voice(2, Default::default(), Vec::new());
        second.attributes.tempo = Some(scores_core::Tempo { bpm: 60.0 });
        score.parts[0].measures.push(second);

        let mut losses = LossReport::new();
        RtttlFormat.write_reporting(&score, &mut losses).unwrap();
        assert_eq!(losses.get("tempo marks, rounded"), 1, "{losses}");
        assert_eq!(losses.get("tempo changes"), 1, "{losses}");
        assert_eq!(losses.get("slurs"), 1, "{losses}");
        assert_eq!(losses.get("dynamics"), 1, "{losses}");
        assert_eq!(losses.get("articulations"), 1, "{losses}");
        assert_eq!(losses.get("grace notes"), 1, "{losses}");
        assert_eq!(losses.get("chords"), 1, "{losses}");
        assert_eq!(losses.get("extra voices"), 1, "{losses}");
        assert_eq!(losses.get("extra parts"), 1, "{losses}");
    }
}
