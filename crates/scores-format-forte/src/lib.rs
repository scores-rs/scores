//! Forte plugin: reads `.fnf` files from Forte (Lugert Verlag's notation
//! program, discontinued in 2025). Read-only, like the Finale plugin.
//!
//! Decoding the file is [`forte_scores`]'s job; this crate translates its
//! document into a [`Score`].
//!
//! What it reads:
//! - Staves, named from their staff text. A grand staff (Forte keeps both
//!   staves of a piano part in one staff) becomes one part on two staves.
//! - Notes, chords and rests with their pitch (MIDI pitch plus the step
//!   it's spelled on), duration, dots and tuplets. Overlapping events in a
//!   staff are spread over voices, and gaps are filled with rests.
//! - Time signatures (a pickup measure shows the full measure's), key
//!   signatures (major) and treble/bass clefs.
//! - Ties, slurs, beams, staccato and accent marks, and dynamics (ppp to
//!   fff).
//! - Chord symbols (root, bass and the suffix text).
//! - Lyrics, as one verse: a syllable ending in `-` continues the word,
//!   one ending in `_` gets an extender.
//! - Tempo marks, and fermatas (Forte keeps those only as the tempo
//!   changes it plays them with). Double and final barlines, repeat signs
//!   (a repeat sign inside a measure, which Forte allows to complete a
//!   pickup, goes on that measure's barline).
//! - Title (further lines as the subtitle), copyright, and the composer
//!   text, split by its labels ("Musik:", "Text:", "Musik u. Text:",
//!   "Arranged by", ...) into composer, lyricist and arranger.
//!
//! Not read yet: other clefs and articulations, minor keys (read as their
//! relative major), voltas, D.C./D.S. marks, grace notes, instruments and
//! transposition, staff texts and other header texts. 128th notes are
//! read as 64ths.
//!
//! What the file holds that isn't read, or is read only approximately
//! (128th notes), is reported through [`FormatReader::read_reporting`].

mod convert;

use forte_scores::{FnfFile, ForteError};
use scores_core::{Format, FormatReader, FormatWriter, LossReport, Result, Score, ScoresError};

pub struct ForteFormat;

impl FormatReader for ForteFormat {
    fn read_reporting(&self, data: &[u8], losses: &mut LossReport) -> Result<Score> {
        let file = FnfFile::from_bytes(data).map_err(|e| match e {
            ForteError::Container(e) => ScoresError::Io(e),
            other => ScoresError::Parse(other.to_string()),
        })?;
        Ok(convert::convert(&file.document, losses))
    }
}

impl FormatWriter for ForteFormat {
    fn can_write(&self) -> bool {
        false
    }

    fn write_reporting(&self, _score: &Score, _losses: &mut LossReport) -> Result<Vec<u8>> {
        Err(ScoresError::Unsupported(
            "writing Forte files (the format is read-only)".into(),
        ))
    }
}

impl Format for ForteFormat {
    fn id(&self) -> &'static str {
        "forte"
    }

    fn name(&self) -> &'static str {
        "Forte"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["fnf"]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use forte_scores::Document;
    use forte_scores::conductor::{
        Barline, Conductor, ConductorMeasure, ConductorStaff, FlowControl, FlowKind, Meter, Tempo,
        Text, TextKind,
    };
    use forte_scores::note::{Chord, Note, NoteId, Rest};
    use forte_scores::staff::{
        ChordRoot, ChordSymbol, Clef, ClefKind, Dynamic, DynamicMark, Element, Key, Measure, Span,
        Staff,
    };
    use scores_core::{
        BarlineType, Clef as ScoreClef, Dynamic as ScoreDynamic, Event, Pitch, Step, Tie,
    };

    fn note(id: usize, time: f32, midi: u8, step: u8, value: u8, lower: bool) -> Note {
        Note {
            id: NoteId(id),
            time,
            lower,
            midi,
            step,
            value,
            dots: 0,
            accidental: None,
            articulations: Vec::new(),
        }
    }

    fn text(kind: TextKind, text: &str) -> Text {
        Text {
            kind,
            text: text.into(),
        }
    }

    /// Two measures of 2/4 on a grand staff: a half-note A tied over the
    /// barline in the bass, a chord and a rest above.
    fn document() -> Document {
        let measure = |start: f32, elements| Measure {
            start,
            staves: 2,
            elements,
        };
        let staff = Staff {
            texts: vec![text(TextKind::StaffName, "Klavier")],
            measures: vec![
                measure(
                    0.0,
                    vec![
                        Element::Clef(Clef {
                            kind: ClefKind::Bass,
                            lower: true,
                        }),
                        Element::Key(Key {
                            fifths: -1,
                            lower: false,
                        }),
                        Element::ChordSymbol(ChordSymbol {
                            time: 0.0,
                            lower: false,
                            root: ChordRoot { step: 3, alter: 0 },
                            bass: None,
                            suffix: String::new(),
                        }),
                        Element::Chord(Chord {
                            time: 0.0,
                            lower: false,
                            value: 2,
                            // The members' own codes don't count.
                            notes: vec![
                                note(1, 0.0, 65, 3, 8, false),
                                note(2, 0.0, 69, 5, 8, false),
                            ],
                        }),
                        Element::Note(note(3, 0.0, 45, 5, 2, true)),
                    ],
                ),
                measure(
                    2.0,
                    vec![
                        Element::Note(note(4, 2.0, 45, 5, 2, true)),
                        Element::Rest(Rest {
                            time: 2.0,
                            lower: false,
                            value: 2,
                            dots: 0,
                        }),
                    ],
                ),
            ],
            ties: vec![Span {
                notes: vec![NoteId(3), NoteId(4)],
            }],
            slurs: Vec::new(),
            dynamics: vec![Dynamic {
                time: 0.0,
                lower: false,
                mark: DynamicMark::Mf,
            }],
        };
        Document {
            version: 10,
            edition: None,
            program_version: None,
            conductor: Conductor {
                staff: ConductorStaff {
                    meters: vec![Meter {
                        time: 0.0,
                        beats: 2,
                        beat_type: 4,
                        shown: None,
                    }],
                    tempos: vec![
                        Tempo {
                            time: 0.0,
                            bpm: 120.007,
                            fermata: false,
                            fermata_start: false,
                        },
                        Tempo {
                            time: 2.0,
                            bpm: 60.0,
                            fermata: true,
                            fermata_start: true,
                        },
                    ],
                    texts: vec![
                        text(TextKind::Title, "Sample"),
                        text(TextKind::Composer, "Musik:\r\nSomeone"),
                        text(TextKind::Copyright, "(c) Someone"),
                    ],
                    measures: vec![
                        ConductorMeasure {
                            barlines: vec![Barline::SystemStart, Barline::Regular],
                        },
                        ConductorMeasure {
                            barlines: vec![Barline::Final],
                        },
                    ],
                    flow_controls: vec![FlowControl {
                        time: 4.0,
                        kind: FlowKind::RepeatEnd,
                    }],
                },
                staves: vec![staff],
            },
        }
    }

    #[test]
    fn translates_a_document() {
        let score = convert::convert(&document(), &mut LossReport::new());
        assert_eq!(score.title.as_deref(), Some("Sample"));
        assert_eq!(score.composer.as_deref(), Some("Someone"));
        assert_eq!(score.credits.copyright.as_deref(), Some("(c) Someone"));
        assert_eq!(score.parts.len(), 1, "a grand staff makes one part");
        let part = &score.parts[0];
        assert_eq!(part.name.as_deref(), Some("Klavier"));
        assert_eq!(part.staves, 2);
        let staff_of = |m: &scores_core::Measure, staff: u8| {
            let voices: Vec<_> = m.voices.iter().filter(|v| v.staff == staff).collect();
            assert_eq!(voices.len(), 1, "{m:?}");
            voices[0].clone()
        };

        let first = &part.measures[0];
        assert_eq!(first.attributes.key_signature.unwrap().fifths, -1);
        assert_eq!(first.attributes.tempo.unwrap().bpm, 120.0);
        let Event::Chord(notes) = &staff_of(first, 0).events[0] else {
            panic!("expected a chord");
        };
        assert_eq!(notes[0].duration.quarter_length(), 2.0);
        assert_eq!(notes[0].pitch, Pitch::new(Step::F, 0, 4));
        assert_eq!(notes[0].dynamic, Some(ScoreDynamic::Mf));
        assert!(notes[0].chord_symbol.is_some());
        let Event::Rest(rest) = &staff_of(&part.measures[1], 0).events[0] else {
            panic!("expected a rest");
        };
        assert!(rest.fermata);

        assert_eq!(first.attributes.clef_of(1), Some(ScoreClef::Bass));
        let ties: Vec<Tie> = part
            .measures
            .iter()
            .map(|m| match &staff_of(m, 1).events[..] {
                [Event::Note(n)] => n.tie,
                other => panic!("expected one note, got {other:?}"),
            })
            .collect();
        assert_eq!(ties, [Tie::Start, Tie::Stop]);
        let last = &part.measures[1].barline;
        assert_eq!(last.kind, BarlineType::LightHeavy);
        assert_eq!(last.repeat_end, Some(2));
    }

    #[test]
    fn translates_a_document_without_staves() {
        let mut document = document();
        document.conductor.staves.clear();
        assert!(
            convert::convert(&document, &mut LossReport::new())
                .parts
                .is_empty()
        );
    }

    #[test]
    fn rejects_other_files() {
        assert!(ForteFormat.read(b"not a score").is_err());
    }

    /// [`document`] with its lower staff left out, so nothing in it is
    /// lost.
    fn single_staff_document() -> Document {
        let mut document = document();
        let staff = &mut document.conductor.staves[0];
        for measure in &mut staff.measures {
            measure.staves = 1;
            measure.elements.retain(|e| match e {
                Element::Note(n) => !n.lower,
                Element::Clef(c) => !c.lower,
                Element::Key(k) => !k.lower,
                Element::Rest(r) => !r.lower,
                Element::Chord(c) => !c.lower,
                Element::ChordSymbol(c) => !c.lower,
                _ => true,
            });
        }
        staff.ties.clear();
        document
    }

    #[test]
    fn plain_document_loses_nothing() {
        let mut losses = LossReport::new();
        let score = convert::convert(&single_staff_document(), &mut losses);
        assert_eq!(score.parts.len(), 1);
        assert!(losses.is_empty(), "{losses}");
    }

    #[test]
    fn reports_what_is_not_read() {
        use forte_scores::note::Articulation;
        use forte_scores::staff::Lyric;

        let mut document = single_staff_document();
        let staff = &mut document.conductor.staves[0];
        let mut short = note(5, 2.0, 72, 0, 8, false);
        short.articulations = vec![Articulation::Other(9)];
        staff.measures[1].elements.extend([
            Element::Note(short),
            // Between the notes.
            Element::Lyric(Lyric {
                time: 2.01,
                lower: false,
                text: "la".into(),
            }),
            Element::Clef(Clef {
                kind: ClefKind::Other(1),
                lower: false,
            }),
        ]);
        staff.dynamics.push(Dynamic {
            time: 2.0,
            lower: false,
            mark: DynamicMark::Other(12),
        });
        document
            .conductor
            .staff
            .texts
            .push(text(TextKind::Other(5), "Somewhere"));
        document.conductor.staff.flow_controls.push(FlowControl {
            time: 2.0,
            kind: FlowKind::Other(4),
        });

        let mut losses = LossReport::new();
        convert::convert(&document, &mut losses);
        assert_eq!(losses.get("lyrics not under a note"), 1, "{losses}");
        assert_eq!(losses.get("128th notes, read as 64ths"), 1, "{losses}");
        assert_eq!(
            losses.get("articulations other than staccato and accent"),
            1,
            "{losses}"
        );
        assert_eq!(
            losses.get("clefs other than treble and bass"),
            1,
            "{losses}"
        );
        assert_eq!(losses.get("unrecognized dynamics"), 1, "{losses}");
        assert_eq!(losses.get("other texts"), 1, "{losses}");
        assert_eq!(
            losses.get("repeat and jump marks other than repeat signs"),
            1,
            "{losses}"
        );
    }

    #[test]
    fn reads_lyrics_onto_notes() {
        use forte_scores::staff::Lyric;
        let lyric = |time: f32, text: &str| {
            Element::Lyric(Lyric {
                time,
                lower: false,
                text: text.into(),
            })
        };
        let mut document = single_staff_document();
        let staff = &mut document.conductor.staves[0];
        staff.measures[0].elements.push(lyric(0.0, "Hap-"));
        staff.measures[1].elements[0] = Element::Note(note(9, 2.0, 67, 4, 2, false));
        staff.measures[1].elements.push(lyric(2.0, "py_"));
        let mut losses = LossReport::new();
        let score = convert::convert(&document, &mut losses);
        assert!(losses.is_empty(), "{losses}");
        let measures = &score.parts[0].measures;
        let Event::Chord(notes) = &measures[0].voices[0].events[0] else {
            panic!("expected a chord");
        };
        assert_eq!(notes[0].lyrics.len(), 1);
        assert_eq!(notes[0].lyrics[0].text, "Hap");
        assert_eq!(notes[0].lyrics[0].syllabic, scores_core::Syllabic::Begin);
        assert!(notes[1].lyrics.is_empty(), "only the chord's first note");
        let Event::Note(second) = &measures[1].voices[0].events[0] else {
            panic!("expected a note");
        };
        assert_eq!(second.lyrics[0].text, "py");
        assert_eq!(second.lyrics[0].syllabic, scores_core::Syllabic::End);
        assert!(second.lyrics[0].extend);
    }

    #[test]
    fn reads_beams() {
        use scores_core::Beam;
        let mut document = single_staff_document();
        let staff = &mut document.conductor.staves[0];
        // Four eighths in place of the second measure's rest, the first
        // three beamed.
        staff.measures[1].elements = (0..4)
            .map(|i| Element::Note(note(10 + i, 2.0 + 0.5 * i as f32, 60, 0, 4, false)))
            .chain([Element::Beam(vec![NoteId(10), NoteId(11), NoteId(12)])])
            .collect();
        let score = convert::convert(&document, &mut LossReport::new());
        let beams: Vec<Option<Beam>> = score.parts[0].measures[1].voices[0]
            .events
            .iter()
            .map(|e| e.notes()[0].beam)
            .collect();
        assert_eq!(
            beams,
            [
                Some(Beam::Begin),
                Some(Beam::Continue),
                Some(Beam::End),
                None
            ]
        );
    }

    #[test]
    fn reads_credits_from_the_header_texts() {
        let credits = |title: &str, composer: &str| {
            let mut document = single_staff_document();
            document.conductor.staff.texts = vec![
                text(TextKind::Title, title),
                text(TextKind::Composer, composer),
            ];
            convert::convert(&document, &mut LossReport::new())
        };
        let score = credits(
            "Star Wars\r\nMain Theme",
            "Musik: Heinrich Rohr 1954\r\n  Text:  Maria Ferschl 1954",
        );
        assert_eq!(score.title.as_deref(), Some("Star Wars"));
        assert_eq!(score.credits.subtitle.as_deref(), Some("Main Theme"));
        assert_eq!(score.composer.as_deref(), Some("Heinrich Rohr 1954"));
        assert_eq!(
            score.credits.lyricist.as_deref(),
            Some("Maria Ferschl 1954")
        );

        let score = credits("Song", "Musik und Text\r\nUnmada");
        assert_eq!(score.composer.as_deref(), Some("Unmada"));
        assert_eq!(score.credits.lyricist.as_deref(), Some("Unmada"));
        assert_eq!(score.credits.subtitle, None);

        let score = credits("Song", "Arranged by MICHAEL SWEENEY");
        assert_eq!(score.composer, None);
        assert_eq!(score.credits.arranger.as_deref(), Some("MICHAEL SWEENEY"));

        // An unfilled template names no one; a plain name is the composer's.
        assert_eq!(credits("Song", "Musik u. Text:").composer, None);
        let score = credits("Song", "Textor Traditional");
        assert_eq!(score.composer.as_deref(), Some("Textor Traditional"));
        assert_eq!(score.credits.lyricist, None);
    }
}
