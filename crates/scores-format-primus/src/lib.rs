//! PriMus plugin, on top of the [`primus_scores`] crate's reader/writer
//! for `.pri` files (the undocumented native format of the PriMus
//! notation program, reverse-engineered by that crate).
//!
//! Each PriMus staff is a [`Part`](scores_core::Part), and the staves a
//! brace joins (a piano's grand staff) are one part on as many staves; its
//! voices are the measure's [`Voice`](scores_core::Voice)s. A multi-staff
//! part is written as consecutive staves joined by a brace, their barlines
//! drawn through (cross-staff notes stay on their voice's staff: PriMus
//! has none). A staff's first voice is always
//! read (its empty measures as rests filling the measure); further voices
//! only where they hold notes. A multi-piece document's further pieces
//! ("Stücke") are read into [`Score::pieces`](scores_core::Score::pieces)
//! (their measures as long as their time signatures); only the first is
//! written. Pitches are the written ones, as PriMus
//! stores them, and so are key signatures (PriMus stores the sounding key;
//! a transposing staff's written key is derived from it). Each staff's
//! General MIDI program and transposition are read into its
//! [`Instrument`](scores_core::Instrument) and written back; drum staves
//! read their General MIDI percussion keys as pitches.
//!
//! Writing starts from an embedded template (PriMus Free's own
//! "Singstimme": one treble staff), copying its staff for every further
//! part and adding voices as needed (a piano sound where a part has no
//! MIDI program). PriMus
//! stores a measure's actual length apart from its time signature (for
//! pickups and shortened or lengthened measures) and needs every voice to
//! fill it: each measure is as long as its longest voice (an empty one as
//! its time signature), and shorter voices are filled up with rests.
//! Durations PriMus can't write (more than two dots, tuplets that don't
//! divide into whole ticks) are quantized.
//!
//! Beyond pitches, rhythm (dots, tuplets; longas and breves too), chords,
//! ties, rests, key signatures and tempo, these are read and written:
//!
//! - **Credits**: title, subtitle, composer, lyricist (PriMus's one slot
//!   for a lyricist or arranger; an arranger is written there when there
//!   is no lyricist) and copyright; full and short part names.
//! - **Lyrics**: every verse's syllables, with hyphens and extenders, and
//!   verse labels ("1.", "Chor:") on read (they can't be written).
//! - **Texts**: free measure texts (above the score: the top part's;
//!   with a staff: that part's) and texts on notes, as text directions at
//!   the measure's start or the note's position; rehearsal marks.
//! - **Clefs**: every PriMus clef (soprano, mezzo-soprano and baritone C
//!   clefs, 15ma bassa and tab clefs included), at a measure's start or
//!   partway through it. The model's French violin, baritone F, 15ma and
//!   blank clefs are written as the nearest PriMus has.
//! - **Time signatures**: numbers, C and ¢, and two-part composite meters
//!   (3/8 + 2/8).
//! - **Cue notes** (cue-size notes and chords; cue rests are written full
//!   size).
//! - **Dynamics**: PriMus's dynamic symbols (p..pppp, f..ffff, mp, mf, fp,
//!   sfp, sfpp, fz, sf, sfz). Others (rf, rfz, sffz, n, ...) are dropped.
//! - **Hairpins**: `SPAN` hairpins, paired with a [`Wedge::Stop`] on the
//!   last note they cover, in the same voice.
//! - **Articulations**: staccato, tenuto, detached legato (tenuto +
//!   staccato), accent, strong accent (the `^` wedge; the inverted and
//!   heavy wedges are read as it too), staccatissimo (the stroke), spiccato (the wedge), scoop, plop, falloff, doit, breath mark
//!   and caesura.
//! - **Ornaments**: trill mark, wavy line (trill wave; hooked ones are read
//!   as it too), mordent, inverted
//!   mordent (PriMus's short trill; [`Ornament::Shake`] is written as it
//!   too), turn, and tremolos on one note or alternating between two.
//!   PriMus's symbols belong to a
//!   whole chord: a chord's marks are merged on write and put on its first
//!   note on read.
//! - **Fermatas** on notes and rests.
//! - **Technical marks**: up- and down-bow, harmonic, open and stopped
//!   marks, fingerings 0-6 and string numbers 1-3.
//! - **Lines**: ottavas (8va/8vb/15ma/15mb), sustain pedal brackets and
//!   pedal signs, glissandos (straight or wavy), continuation and other
//!   lines between notes; arpeggios (plain, up, down).
//! - **Tablature**: a tablature staff's tuning and each note's string and
//!   fret (a tuning on a staff not in the tab clef, and capos, can't be
//!   written).
//! - **Beams and stems**: beams set by hand (a group's first and last
//!   note, or a note left unbeamed), and stem directions fixed for a whole
//!   voice (a staff's several voices pointing up and down is PriMus's
//!   default, not read as fixed; mixed directions in a voice can't be
//!   written).
//! - **Grace notes**, slashed or not. One not followed by a note in its
//!   measure is dropped.
//! - **Chord symbols** above notes and rests, as far as PriMus's chord
//!   types reach (see [`primus_scores::ChordSymbol::parse`]); N.C. and
//!   others it can't name are dropped.
//! - **Repeats and endings**: repeat barlines and "1." / "2." brackets
//!   (repeat counts other than 2 are not expressible; a repeat start at the
//!   very first measure is implicit in PriMus).
//! - **Barline style**: double, heavy-light, thin-heavy-thin, final,
//!   invisible, dotted, dashed.
//! - **Navigation**: D.C./D.S. (al Fine/al Coda), Fine, To Coda and Coda as
//!   free measure texts (read when a text spells one), the segno as
//!   PriMus's segno symbol on the measure's first note (or a text).
//!
//! - **Slurs** (`SPAN` kind 0; solid, dotted or dashed) and
//!   **noteheads** (cross, circled cross, diamond, triangle, square,
//!   slash), on notes and chord tones. On write a slur runs from a start
//!   mark to the next stop; one never stopped is dropped. Drum notes keep
//!   their drum map's noteheads.
//!
//! PriMus's layout (positions, stems, beams, systems) has no place in the
//! shared model and is dropped.
//!
//! What a conversion drops or approximates, layout aside, is reported
//! through [`FormatReader::read_reporting`] and
//! [`FormatWriter::write_reporting`]: bends, clusters and further pieces
//! on read, for instance, and repeat counts, minor and church
//! modes, clefs PriMus lacks and marks it has no symbol for on write.
//!
//! [`Wedge::Stop`]: scores_core::Wedge::Stop
//! [`Ornament::Shake`]: scores_core::Ornament::Shake

mod convert;
mod read;
mod write;

use scores_core::{Format, FormatReader, FormatWriter, LossReport, Result, Score};

pub struct PrimusFormat;

impl FormatReader for PrimusFormat {
    fn read_reporting(&self, data: &[u8], losses: &mut LossReport) -> Result<Score> {
        read::read(data, losses)
    }
}

impl FormatWriter for PrimusFormat {
    fn write_reporting(&self, score: &Score, losses: &mut LossReport) -> Result<Vec<u8>> {
        write::write(score, losses)
    }
}

impl Format for PrimusFormat {
    fn id(&self) -> &'static str {
        "primus"
    }

    fn name(&self) -> &'static str {
        "PriMus"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["pri"]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scores_core::{
        Articulation, Barline, BarlineType, ChordSymbol, Clef, Duration, Dynamic, Ending, Event,
        Instrument, KeySignature, Measure, MeasureAttributes, Mode, Navigation, Note, NoteValue,
        Notehead, Ornament, Part, Pitch, Rest, Slur, Step, Tempo, Tie, TimeSignature,
        Transposition, Tuplet, Voice, Wedge,
    };

    fn note(step: Step, octave: i8, value: NoteValue) -> Note {
        Note::new(Pitch::new(step, 0, octave), Duration::new(value), Tie::None)
    }

    fn quarter(step: Step, octave: i8) -> Event {
        Event::Note(note(step, octave, NoteValue::Quarter))
    }

    fn attributes() -> MeasureAttributes {
        MeasureAttributes {
            lower_clefs: Vec::new(),
            time_signature: Some(TimeSignature::new(4, 4)),
            key_signature: Some(KeySignature {
                fifths: 0,
                mode: Mode::Major,
            }),
            clef: Some(Clef::Treble),
            tempo: Some(Tempo { bpm: 120.0 }),
        }
    }

    fn score(measures: Vec<Measure>) -> Score {
        Score {
            pieces: Vec::new(),
            credits: Default::default(),
            title: Some("Scale".into()),
            composer: Some("Anon.".into()),
            parts: vec![Part {
                capo: 0,
                tuning: Vec::new(),
                staves: 1,
                short_name: None,
                id: "P1".into(),
                name: Some("Flöte".into()),
                measures,
                instrument: Default::default(),
            }],
        }
    }

    fn scale() -> Score {
        let steps = [Step::C, Step::D, Step::E, Step::F];
        score(vec![Measure::single_voice(
            1,
            attributes(),
            steps.iter().map(|&s| quarter(s, 4)).collect(),
        )])
    }

    fn round_trip(score: &Score) -> Score {
        let bytes = PrimusFormat.write(score).unwrap();
        PrimusFormat.read(&bytes).unwrap()
    }

    fn events(score: &Score, part: usize, measure: usize) -> &[Event] {
        &score.parts[part].measures[measure].voices[0].events
    }

    #[test]
    fn reads_what_primus_scores_writes() {
        let bytes = PrimusFormat.write(&scale()).unwrap();
        let file = primus_scores::PriFile::from_bytes(&bytes).unwrap();
        assert_eq!(file.document.voice_notes(0).unwrap().len(), 4);
    }

    #[test]
    fn round_trips_metadata_and_pitches() {
        let back = round_trip(&scale());
        assert_eq!(back.title.as_deref(), Some("Scale"));
        assert_eq!(back.composer.as_deref(), Some("Anon."));
        assert_eq!(back.parts[0].name.as_deref(), Some("Flöte"));
        let first = &back.parts[0].measures[0];
        assert_eq!(first.attributes.time_signature, attributes().time_signature);
        assert_eq!(first.attributes.clef, Some(Clef::Treble));
        assert_eq!(first.attributes.tempo, Some(Tempo { bpm: 120.0 }));
        assert_eq!(events(&back, 0, 0), events(&scale(), 0, 0));
    }

    #[test]
    fn round_trips_rhythm_chords_and_ties() {
        let mut dotted = note(Step::G, 4, NoteValue::Quarter);
        dotted.duration = Duration::dotted(NoteValue::Quarter, 1);
        let triplet = |step| {
            let mut n = note(step, 5, NoteValue::Eighth);
            n.duration.tuplet = Some(Tuplet {
                actual: 3,
                normal: 2,
            });
            Event::Note(n)
        };
        let mut tied = note(Step::B, 4, NoteValue::Eighth);
        tied.tie = Tie::Start;
        let mut sharp = note(Step::F, 4, NoteValue::Half);
        sharp.pitch.alter = 1;
        let mut end = note(Step::B, 4, NoteValue::Half);
        end.tie = Tie::Stop;
        let measures = vec![
            Measure::single_voice(
                1,
                attributes(),
                vec![
                    Event::Note(dotted),
                    triplet(Step::C),
                    triplet(Step::D),
                    triplet(Step::E),
                    Event::Rest(Rest::new(Duration::new(NoteValue::Quarter))),
                    Event::Note(tied),
                ],
            ),
            Measure::single_voice(
                2,
                MeasureAttributes::default(),
                vec![
                    Event::Note(end),
                    Event::Chord(vec![note(Step::C, 4, NoteValue::Half), sharp]),
                ],
            ),
        ];
        let original = score(measures);
        let back = round_trip(&original);
        assert_eq!(events(&back, 0, 0), events(&original, 0, 0));
        assert_eq!(events(&back, 0, 1), events(&original, 0, 1));
    }

    #[test]
    fn keeps_short_measures_and_fills_empty_ones() {
        let measures = vec![
            Measure::single_voice(1, attributes(), vec![quarter(Step::C, 4)]),
            Measure::single_voice(2, MeasureAttributes::default(), vec![quarter(Step::D, 4)]),
            Measure::single_voice(3, MeasureAttributes::default(), vec![]),
        ];
        let back = round_trip(&score(measures));
        // Short measures stay short, as PriMus stores them.
        assert_eq!(events(&back, 0, 0), [quarter(Step::C, 4)]);
        assert_eq!(events(&back, 0, 1), [quarter(Step::D, 4)]);
        assert!(matches!(events(&back, 0, 2), [Event::Rest(_)]));
    }

    #[test]
    fn round_trips_marks() {
        let mut first = note(Step::C, 4, NoteValue::Quarter);
        first.dynamic = Some(Dynamic::Mf);
        first.articulations = vec![Articulation::Staccato, Articulation::Accent];
        first.wedge = Some(Wedge::CrescendoStart);
        first.chord_symbol = ChordSymbol::parse("Am7");
        let mut second = note(Step::D, 4, NoteValue::Quarter);
        second.ornaments = vec![Ornament::TrillMark];
        let mut third = note(Step::E, 4, NoteValue::Quarter);
        third.wedge = Some(Wedge::Stop);
        third.articulations = vec![Articulation::DetachedLegato];
        let mut fourth = note(Step::F, 4, NoteValue::Quarter);
        fourth.fermata = true;
        let mut grace = note(Step::G, 4, NoteValue::Eighth);
        grace.grace = true;
        let events_in = vec![
            Event::Note(first),
            Event::Note(second),
            Event::Note(grace),
            Event::Note(third),
            Event::Note(fourth),
        ];
        let original = score(vec![Measure::single_voice(1, attributes(), events_in)]);
        let back = round_trip(&original);
        assert_eq!(events(&back, 0, 0), events(&original, 0, 0));
    }

    #[test]
    fn round_trips_repeats_endings_and_navigation() {
        let bar = |n| Measure::single_voice(n, MeasureAttributes::default(), vec![]);
        let mut measures: Vec<Measure> = (1..=5).map(bar).collect();
        measures[0].attributes = attributes();
        measures[1].barline.repeat_start = true;
        measures[1].navigation = vec![Navigation::Segno];
        measures[2].barline = Barline {
            repeat_end: Some(2),
            ending: Some(Ending {
                numbers: vec![1],
                measures: 1,
                closed: true,
            }),
            ..Barline::default()
        };
        measures[3].barline.ending = Some(Ending {
            numbers: vec![2],
            measures: 1,
            closed: false,
        });
        measures[3].navigation = vec![Navigation::DalSegnoAlFine];
        measures[4].barline.kind = BarlineType::LightHeavy;
        measures[4].navigation = vec![Navigation::Fine];
        let back = round_trip(&score(measures.clone()));
        for (a, b) in measures.iter().zip(&back.parts[0].measures) {
            assert_eq!(a.barline, b.barline, "measure {}", a.number);
            assert_eq!(a.navigation, b.navigation, "measure {}", a.number);
        }
    }

    #[test]
    fn round_trips_several_parts_and_voices() {
        let mut lower = Measure::single_voice(
            1,
            MeasureAttributes {
                clef: Some(Clef::Bass),
                ..attributes()
            },
            vec![Event::Note(note(Step::C, 3, NoteValue::Whole))],
        );
        lower.voices.push(Voice {
            staff: 0,
            number: 2,
            events: vec![Event::Note(note(Step::G, 2, NoteValue::Whole))],
        });
        let mut original = scale();
        original.parts.push(Part {
            capo: 0,
            tuning: Vec::new(),
            staves: 1,
            short_name: None,
            id: "P2".into(),
            name: Some("Bass".into()),
            measures: vec![lower.clone()],
            instrument: Default::default(),
        });
        original.parts[0].measures[0].attributes.key_signature = Some(KeySignature {
            fifths: -2,
            mode: Mode::Major,
        });
        let back = round_trip(&original);
        assert_eq!(back.parts.len(), 2);
        assert_eq!(back.parts[1].name.as_deref(), Some("Bass"));
        let bass = &back.parts[1].measures[0];
        assert_eq!(bass.attributes.clef, Some(Clef::Bass));
        assert_eq!(bass.attributes.key_signature.map(|k| k.fifths), Some(-2));
        assert_eq!(bass.voices, lower.voices);
    }

    #[test]
    fn round_trips_grand_staves() {
        // A piano on two staves between two single-staff parts.
        let mut piano = scale().parts.remove(0);
        piano.name = Some("Klavier".into());
        piano.staves = 2;
        let measure = &mut piano.measures[0];
        measure.attributes.set_clef(1, Some(Clef::Bass));
        measure.voices.push(Voice {
            number: 2,
            staff: 1,
            events: vec![Event::Note(note(Step::C, 3, NoteValue::Whole))],
        });
        measure.directions.push(scores_core::Direction {
            position: 0.0,
            text: "legato".into(),
            placement: scores_core::Placement::Below,
            staff: 1,
        });
        let mut original = scale();
        original.parts.push(piano.clone());
        original.parts.push(scale().parts.remove(0));
        let mut losses = LossReport::new();
        let bytes = PrimusFormat
            .write_reporting(&original, &mut losses)
            .unwrap();
        assert!(losses.is_empty(), "{losses}");
        let mut losses = LossReport::new();
        let back = PrimusFormat.read_reporting(&bytes, &mut losses).unwrap();
        assert!(losses.is_empty(), "{losses}");
        assert_eq!(back.parts.len(), 3);
        assert_eq!(back.parts[2].staves, 1);
        let read = &back.parts[1];
        assert_eq!(read.staves, 2);
        assert_eq!(read.name.as_deref(), Some("Klavier"));
        let measure = &read.measures[0];
        assert_eq!(measure.attributes.clef_of(1), Some(Clef::Bass));
        assert_eq!(measure.voices, piano.measures[0].voices);
        assert_eq!(measure.directions, piano.measures[0].directions);

        // Cross-staff notes stay on their voice's staff.
        let mut crossing = original.clone();
        crossing.parts[1].measures[0].voices[0].events[0] = {
            let mut n = note(Step::C, 3, NoteValue::Quarter);
            n.staff = Some(1);
            Event::Note(n)
        };
        let mut losses = LossReport::new();
        PrimusFormat
            .write_reporting(&crossing, &mut losses)
            .unwrap();
        assert_eq!(losses.get("cross-staff notes"), 1, "{losses}");
    }

    #[test]
    fn round_trips_tablature_beams_and_stems() {
        // A guitar tab staff: an open high E and a C on the A string's
        // third fret, then a beamed pair with stems down.
        let guitar: Vec<Pitch> = [(Step::E, 4), (Step::B, 3), (Step::G, 3), (Step::D, 3)]
            .into_iter()
            .chain([(Step::A, 2), (Step::E, 2)])
            .map(|(step, octave)| Pitch::new(step, 0, octave))
            .collect();
        let tabbed = |step, octave, string, fret, value| {
            let mut n = note(step, octave, value);
            n.tab = Some(scores_core::TabPosition { string, fret });
            n.stem = Some(scores_core::Stem::Down);
            n
        };
        let mut first = tabbed(Step::G, 3, 3, 0, NoteValue::Eighth);
        first.beam = Some(scores_core::Beam::Begin);
        let mut second = tabbed(Step::B, 3, 2, 0, NoteValue::Eighth);
        second.beam = Some(scores_core::Beam::End);
        let events = vec![
            Event::Note(tabbed(Step::E, 4, 1, 0, NoteValue::Quarter)),
            Event::Note(tabbed(Step::C, 3, 5, 3, NoteValue::Quarter)),
            Event::Note(first),
            Event::Note(second),
            Event::Note(tabbed(Step::E, 4, 1, 0, NoteValue::Quarter)),
        ];
        let mut original = score(vec![Measure::single_voice(
            1,
            MeasureAttributes {
                clef: Some(Clef::Tab),
                ..attributes()
            },
            events.clone(),
        )]);
        original.parts[0].tuning = guitar.clone();
        let mut losses = LossReport::new();
        let bytes = PrimusFormat
            .write_reporting(&original, &mut losses)
            .unwrap();
        assert!(losses.is_empty(), "{losses}");
        let back = PrimusFormat.read(&bytes).unwrap();
        let part = &back.parts[0];
        assert_eq!(part.tuning, guitar);
        assert_eq!(part.measures[0].attributes.clef, Some(Clef::Tab));
        assert_eq!(part.measures[0].voices[0].events, events);
    }

    #[test]
    fn rejects_garbage() {
        assert!(PrimusFormat.read(b"not a zip").is_err());
    }

    #[test]
    fn round_trips_instruments_and_written_keys() {
        let mut clarinet = scale();
        clarinet.parts[0].instrument = Instrument {
            midi_program: Some(71),
            transposition: Transposition {
                diatonic: -1,
                chromatic: -2,
            },
        };
        // Written D major: PriMus stores the sounding C major.
        clarinet.parts[0].measures[0].attributes.key_signature = Some(KeySignature {
            fifths: 2,
            mode: Mode::Major,
        });
        let bytes = PrimusFormat.write(&clarinet).unwrap();
        let doc = primus_scores::PriFile::from_bytes(&bytes).unwrap().document;
        assert_eq!(doc.key_signatures().unwrap()[0], 0);
        assert_eq!(doc.instrument_transposition(0).unwrap().semitones(), -2);
        let back = PrimusFormat.read(&bytes).unwrap();
        assert_eq!(back.parts[0].instrument, clarinet.parts[0].instrument);
        assert_eq!(
            back.parts[0].measures[0].attributes.key_signature,
            clarinet.parts[0].measures[0].attributes.key_signature
        );
    }

    #[test]
    fn round_trips_unusual_intervals() {
        for transposition in [
            // An augmented second up: nine fifths, beyond a key's range.
            Transposition {
                diatonic: 1,
                chromatic: 3,
            },
            // An augmented unison up: no diatonic steps.
            Transposition {
                diatonic: 0,
                chromatic: 1,
            },
        ] {
            let mut score = scale();
            score.parts[0].instrument.transposition = transposition;
            let bytes = PrimusFormat.write(&score).unwrap();
            let doc = primus_scores::PriFile::from_bytes(&bytes).unwrap().document;
            let stored = doc.instrument_transposition(0).unwrap();
            assert_eq!(stored.semitones(), i32::from(transposition.chromatic));
            let back = PrimusFormat.read(&bytes).unwrap();
            assert_eq!(back.parts[0].instrument.transposition, transposition);
        }
    }

    #[test]
    fn reads_slurs_and_noteheads() {
        use primus_scores::writer::{
            Element, ElementRef as At, Measure as PriMeasure, Note as PriNote, Span, Value,
        };
        let mut file =
            primus_scores::PriFile::from_bytes(include_bytes!("../templates/Singstimme.pri"))
                .unwrap();
        let doc = &mut file.document;
        let specs = vec![
            primus_scores::measures::MeasureSpec::new(
                primus_scores::measures::TimeSignature::new(4, 4),
                0
            );
            2
        ];
        doc.set_measures(&specs, 2).unwrap();
        let q = |step| Element::Note(PriNote::new(step, 0, Value::QUARTER));
        let measures = vec![
            PriMeasure {
                ticks: 3840,
                elements: vec![
                    q(35),
                    q(36),
                    Element::Note(
                        PriNote::new(37, 0, Value::QUARTER)
                            .with_notehead(primus_scores::NoteHead::Cross),
                    ),
                    q(38),
                ],
            },
            PriMeasure {
                ticks: 3840,
                elements: vec![q(39), q(40), q(41), q(42)],
            },
        ];
        let spans = [
            Span::slur(At::new(0, 0), At::new(0, 2)),
            Span::slur(At::new(0, 2), At::new(1, 1)),
        ];
        doc.write_voice_with_spans(0, &measures, &spans).unwrap();
        let bytes = file.to_bytes().unwrap();

        let score = PrimusFormat.read(&bytes).unwrap();
        let notes: Vec<&Note> = score.parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices[0].events)
            .map(|e| match e {
                Event::Note(n) => n,
                _ => panic!("expected notes"),
            })
            .collect();
        let slurs: Vec<Slur> = notes.iter().map(|n| n.slur).collect();
        assert_eq!(
            slurs,
            vec![
                Slur::Start,
                Slur::None,
                Slur::StopStart,
                Slur::None,
                Slur::None,
                Slur::Stop,
                Slur::None,
                Slur::None,
            ]
        );
        assert_eq!(notes[2].notehead, Notehead::Cross);
        assert_eq!(notes[0].notehead, Notehead::Normal);
    }

    #[test]
    fn round_trips_slurs_and_noteheads() {
        let with = |event: Event, slur: Slur, notehead: Notehead| match event {
            Event::Note(mut n) => {
                n.slur = slur;
                n.notehead = notehead;
                Event::Note(n)
            }
            other => other,
        };
        let mut chord = vec![
            note(Step::C, 5, NoteValue::Quarter),
            note(Step::E, 5, NoteValue::Quarter),
        ];
        chord[0].slur = Slur::Stop;
        chord[1].notehead = Notehead::Diamond;
        let mut first = vec![
            with(quarter(Step::C, 4), Slur::Start, Notehead::Cross),
            with(quarter(Step::D, 4), Slur::None, Notehead::Triangle),
            with(quarter(Step::E, 4), Slur::StopStart, Notehead::Square),
            with(quarter(Step::F, 4), Slur::None, Notehead::Slash),
        ];
        // A hairpin alongside, so both kinds of span are written.
        if let Event::Note(n) = &mut first[0] {
            n.wedge = Some(Wedge::CrescendoStart);
        }
        if let Event::Note(n) = &mut first[3] {
            n.wedge = Some(Wedge::Stop);
        }
        let second = vec![
            with(quarter(Step::G, 4), Slur::None, Notehead::CircledCross),
            Event::Chord(chord),
            // A slur without a stop is dropped.
            with(quarter(Step::A, 4), Slur::Start, Notehead::Normal),
            quarter(Step::B, 4),
        ];
        let original = score(vec![
            Measure::single_voice(1, attributes(), first),
            Measure::single_voice(2, MeasureAttributes::default(), second),
        ]);
        let back = round_trip(&original);

        let heads = |e: &Event| match e {
            Event::Note(n) => vec![(n.slur, n.notehead)],
            Event::Chord(notes) => notes.iter().map(|n| (n.slur, n.notehead)).collect(),
            Event::Rest(_) => Vec::new(),
        };
        let marks: Vec<_> = (0..2)
            .flat_map(|m| events(&back, 0, m).iter().flat_map(heads))
            .collect();
        assert_eq!(
            marks,
            vec![
                (Slur::Start, Notehead::Cross),
                (Slur::None, Notehead::Triangle),
                (Slur::StopStart, Notehead::Square),
                (Slur::None, Notehead::Slash),
                (Slur::None, Notehead::CircledCross),
                (Slur::Stop, Notehead::Normal),
                (Slur::None, Notehead::Diamond),
                (Slur::None, Notehead::Normal),
                (Slur::None, Notehead::Normal),
            ]
        );
        let Event::Note(first_note) = &events(&back, 0, 0)[0] else {
            panic!("expected a note")
        };
        assert_eq!(first_note.wedge, Some(Wedge::CrescendoStart));
    }

    #[test]
    fn plain_score_loses_nothing_either_way() {
        let mut losses = LossReport::new();
        let bytes = PrimusFormat.write_reporting(&scale(), &mut losses).unwrap();
        assert!(losses.is_empty(), "{losses}");
        let mut losses = LossReport::new();
        PrimusFormat.read_reporting(&bytes, &mut losses).unwrap();
        assert!(losses.is_empty(), "{losses}");
    }

    #[test]
    fn reports_what_the_model_has_no_place_for_on_read() {
        use primus_scores::measures::{MeasureSpec, MeasureText, TimeSignature as PriTime};
        use primus_scores::writer::{
            Element, ElementRef as At, Measure as PriMeasure, Note as PriNote, Span, Value,
        };
        use primus_scores::{LyricLine, NoteSymbol};
        let mut file =
            primus_scores::PriFile::from_bytes(include_bytes!("../templates/Singstimme.pri"))
                .unwrap();
        let doc = &mut file.document;
        doc.set_measures(&[MeasureSpec::new(PriTime::composite(3, 8, 2, 8), 0)], 1)
            .unwrap();
        doc.set_instrument_clef(0, primus_scores::Clef::TrebleTwoOctavesDown);
        let sung = |step, syllable: &str| {
            Element::Note(
                PriNote::new(step, 0, Value::EIGHTH).with_lyrics(vec![LyricLine::new(syllable)]),
            )
        };
        let measures = vec![PriMeasure {
            ticks: 2400,
            elements: vec![
                Element::Note(
                    PriNote::new(35, 0, Value::EIGHTH).with_symbols(vec![NoteSymbol::new(91)]),
                ),
                sung(36, "la"),
                sung(37, "la"),
                sung(38, "la"),
                sung(39, "la"),
            ],
        }];
        let spans = [Span::ottava(At::new(0, 0), At::new(0, 4), 1)];
        doc.write_voice_with_spans(0, &measures, &spans).unwrap();
        doc.set_measure_texts(&[MeasureText::above(0, "dolce")])
            .unwrap();

        let mut losses = LossReport::new();
        let score = PrimusFormat
            .read_reporting(&file.to_bytes().unwrap(), &mut losses)
            .unwrap();
        assert!(losses.is_empty(), "{losses}");
        // Lyrics, free texts, fingerings and ottavas are the model's own
        // now.
        let measure = &score.parts[0].measures[0];
        let Event::Note(first) = &measure.voices[0].events[0] else {
            panic!("expected a note");
        };
        assert_eq!(first.technical, [scores_core::Technical::Fingering(1)]);
        assert_eq!(
            first.spanners,
            [scores_core::Spanner::start(
                scores_core::SpannerKind::Ottava(1)
            )]
        );
        assert_eq!(measure.directions[0].text, "dolce");
        let sung = measure.voices[0]
            .events
            .iter()
            .filter(|e| matches!(e, Event::Note(n) if !n.lyrics.is_empty()))
            .count();
        assert_eq!(sung, 4);
        // Composite meters and 15ma bassa clefs are the model's own now.
        assert_eq!(losses.get("composite meters"), 0, "{losses}");
        assert_eq!(losses.get("treble 15ma bassa clefs"), 0, "{losses}");
    }

    #[test]
    fn round_trips_lines_technical_marks_arpeggios_and_tremolos() {
        use scores_core::{Arpeggio, LineStyle, Spanner, SpannerKind, Technical};
        let mut score = scale();
        let events = &mut score.parts[0].measures[0].voices[0].events;
        fn at(e: &mut Event) -> &mut Note {
            match e {
                Event::Note(n) => n,
                _ => panic!("expected a note"),
            }
        }
        let ottava = SpannerKind::Ottava(1);
        let pedal = SpannerKind::Pedal { line: true };
        let gliss = SpannerKind::Glissando { wavy: true };
        let line = SpannerKind::Line {
            style: LineStyle::Dashed,
            text: None,
        };
        {
            let n = at(&mut events[0]);
            n.technical = vec![Technical::UpBow, Technical::Fingering(2)];
            n.spanners = vec![
                Spanner::start(ottava.clone()),
                Spanner::start(pedal.clone()),
                Spanner::start(gliss.clone()),
            ];
        }
        {
            let n = at(&mut events[1]);
            n.technical = vec![Technical::StringNumber(3), Technical::Harmonic];
            n.spanners = vec![Spanner::stop(gliss.clone()), Spanner::start(line.clone())];
        }
        at(&mut events[2]).spanners = vec![Spanner::stop(ottava), Spanner::stop(line)];
        at(&mut events[3]).spanners = vec![Spanner::stop(pedal)];
        // A chord rolled upwards, then a two-note tremolo in its place.
        events[2] = Event::Chord(vec![
            {
                let mut n = at(&mut events[2]).clone();
                n.arpeggio = Some(Arpeggio::Up);
                n
            },
            Note::new(
                Pitch::new(Step::G, 0, 4),
                Duration::new(NoteValue::Quarter),
                Tie::None,
            ),
        ]);
        at(&mut events[3]).ornaments.push(Ornament::TremoloPair(2));
        let mut partner = note(Step::A, 4, NoteValue::Eighth);
        partner.duration = Duration::new(NoteValue::Eighth);
        at(&mut events[3]).duration = Duration::new(NoteValue::Eighth);
        events.push(Event::Note(partner));

        let mut losses = LossReport::new();
        let bytes = PrimusFormat.write_reporting(&score, &mut losses).unwrap();
        assert!(losses.is_empty(), "{losses}");
        let back = PrimusFormat.read(&bytes).unwrap();
        let written = &score.parts[0].measures[0].voices[0].events;
        let read = &back.parts[0].measures[0].voices[0].events;
        let first = |e: &Event| match e {
            Event::Note(n) => n.clone(),
            Event::Chord(notes) => notes[0].clone(),
            Event::Rest(_) => panic!("expected a note"),
        };
        assert_eq!(read.len(), written.len());
        for (w, r) in written.iter().zip(read) {
            let (w, r) = (first(w), first(r));
            assert_eq!(r.technical, w.technical);
            assert_eq!(r.spanners, w.spanners);
            assert_eq!(r.arpeggio, w.arpeggio);
            assert_eq!(r.ornaments, w.ornaments);
            assert_eq!(r.duration, w.duration);
        }
    }

    #[test]
    fn round_trips_lyrics_credits_names_and_texts() {
        use scores_core::{Credits, Direction, Lyric, Placement, Syllabic};
        let mut score = scale();
        score.credits = Credits {
            subtitle: Some("for flute".into()),
            lyricist: Some("Someone".into()),
            arranger: None,
            copyright: Some("(c) 2026".into()),
        };
        let part = &mut score.parts[0];
        part.short_name = Some("Fl.".into());
        let measure = &mut part.measures[0];
        measure.rehearsal_mark = Some("A".into());
        measure.directions = vec![
            Direction {
                staff: 0,
                position: 0.0,
                text: "dolce".into(),
                placement: Placement::Above,
            },
            Direction {
                staff: 0,
                position: 2.0,
                text: "rit.".into(),
                placement: Placement::Above,
            },
        ];
        let syllables = [
            ("Hal", Syllabic::Begin, false),
            ("le", Syllabic::Middle, false),
            ("lu", Syllabic::End, false),
            ("ja", Syllabic::Single, true),
        ];
        for (event, (text, syllabic, extend)) in measure.voices[0].events.iter_mut().zip(syllables)
        {
            let Event::Note(n) = event else {
                panic!("expected a note");
            };
            n.lyrics = vec![Lyric {
                syllabic,
                extend,
                ..Lyric::new(1, text)
            }];
        }

        let mut losses = LossReport::new();
        let bytes = PrimusFormat.write_reporting(&score, &mut losses).unwrap();
        assert!(losses.is_empty(), "{losses}");
        let back = PrimusFormat.read(&bytes).unwrap();
        assert_eq!(back.credits, score.credits);
        let part = &back.parts[0];
        assert_eq!(part.short_name.as_deref(), Some("Fl."));
        let measure = &part.measures[0];
        assert_eq!(measure.rehearsal_mark.as_deref(), Some("A"));
        let texts: Vec<(f64, &str)> = measure
            .directions
            .iter()
            .map(|d| (d.position, d.text.as_str()))
            .collect();
        assert_eq!(texts, [(0.0, "dolce"), (2.0, "rit.")]);
        let lyrics: Vec<&Lyric> = measure.voices[0]
            .events
            .iter()
            .filter_map(|e| match e {
                Event::Note(n) => n.lyrics.first(),
                _ => None,
            })
            .collect();
        let expected: Vec<Lyric> = syllables
            .iter()
            .map(|&(text, syllabic, extend)| Lyric {
                syllabic,
                extend,
                ..Lyric::new(1, text)
            })
            .collect();
        assert_eq!(lyrics, expected.iter().collect::<Vec<_>>());
    }

    #[test]
    fn round_trips_verse_labels() {
        use scores_core::{Lyric, Syllabic};
        let mut score = scale();
        let measure = &mut score.parts[0].measures[0];
        let data = [
            ("Hal", Syllabic::Begin, Some("1."), Some("2.")),
            ("le", Syllabic::Middle, None, None),
            ("lu", Syllabic::End, None, None),
            ("ja", Syllabic::Single, None, None),
        ];
        for (event, &(text, syllabic, label1, label2)) in
            measure.voices[0].events.iter_mut().zip(&data)
        {
            let Event::Note(n) = event else {
                panic!("expected a note");
            };
            n.lyrics = vec![
                Lyric {
                    syllabic,
                    label: label1.map(Into::into),
                    ..Lyric::new(1, text)
                },
                Lyric {
                    syllabic,
                    label: label2.map(Into::into),
                    ..Lyric::new(2, text)
                },
            ];
        }
        let mut losses = LossReport::new();
        let bytes = PrimusFormat.write_reporting(&score, &mut losses).unwrap();
        assert!(losses.is_empty(), "{losses}");
        let back = PrimusFormat.read(&bytes).unwrap();
        for (event, &(text, syllabic, label1, label2)) in back.parts[0].measures[0].voices[0]
            .events
            .iter()
            .zip(&data)
        {
            let Event::Note(n) = event else {
                panic!("expected a note");
            };
            assert_eq!(n.lyrics.len(), 2, "note {text}");
            assert_eq!(n.lyrics[0].text, text);
            assert_eq!(n.lyrics[0].syllabic, syllabic);
            assert_eq!(n.lyrics[0].label.as_deref(), label1);
            assert_eq!(n.lyrics[1].text, text);
            assert_eq!(n.lyrics[1].label.as_deref(), label2);
        }
    }

    #[test]
    fn round_trips_clefs_meters_grace_slashes_cues_and_slur_styles() {
        use scores_core::{ClefChange, LineStyle, TimeSymbol};
        let mut score = scale();
        {
            let part = &mut score.parts[0];
            let first = &mut part.measures[0];
            first.attributes.clef = Some(Clef::Soprano);
            let mut cut = TimeSignature::new(2, 2);
            cut.symbol = TimeSymbol::Cut;
            first.attributes.time_signature = Some(cut);
            first.clef_changes.push(ClefChange {
                staff: 0,
                position: 1.0,
                clef: Clef::Bass,
            });
            let events = &mut first.voices[0].events;
            let mut grace = note(Step::D, 4, NoteValue::Eighth);
            grace.grace = true;
            grace.grace_slash = true;
            events.insert(0, Event::Note(grace));
            let Event::Note(n) = &mut events[1] else {
                panic!("expected a note");
            };
            n.cue = true;
            n.slur = Slur::Start;
            n.slur_style = LineStyle::Dashed;
            let Event::Note(n) = &mut events[2] else {
                panic!("expected a note");
            };
            n.slur = Slur::Stop;
        }
        let mut losses = LossReport::new();
        let bytes = PrimusFormat.write_reporting(&score, &mut losses).unwrap();
        assert!(losses.is_empty(), "{losses}");
        let back = PrimusFormat.read(&bytes).unwrap();
        let first = &back.parts[0].measures[0];
        assert_eq!(first.attributes.clef, Some(Clef::Soprano));
        let time = first.attributes.time_signature.unwrap();
        assert_eq!(
            (time.beats, time.beat_type, time.symbol),
            (2, 2, TimeSymbol::Cut)
        );
        assert_eq!(
            first.clef_changes,
            [ClefChange {
                staff: 0,
                position: 1.0,
                clef: Clef::Bass
            }]
        );
        let notes: Vec<&Note> = first.voices[0]
            .events
            .iter()
            .filter_map(|e| match e {
                Event::Note(n) => Some(n),
                _ => None,
            })
            .collect();
        assert!(notes[0].grace && notes[0].grace_slash);
        assert!(notes[1].cue);
        assert_eq!(notes[1].slur, Slur::Start);
        assert_eq!(notes[1].slur_style, LineStyle::Dashed);
        assert_eq!(notes[2].slur, Slur::Stop);
    }

    #[test]
    fn reports_what_primus_cannot_write() {
        let mut marked = note(Step::C, 4, NoteValue::Quarter);
        marked.articulations = vec![Articulation::Stress];
        marked.ornaments = vec![Ornament::Shake, Ornament::Haydn];
        let mut minor = attributes();
        minor.key_signature = Some(KeySignature {
            fifths: 0,
            mode: Mode::Minor,
        });
        let mut measure = Measure::single_voice(
            1,
            minor,
            vec![
                Event::Note(marked),
                quarter(Step::D, 4),
                quarter(Step::E, 4),
                quarter(Step::F, 4),
            ],
        );
        measure.barline.repeat_end = Some(3);
        let mut heavy = Measure::single_voice(
            2,
            MeasureAttributes::default(),
            vec![Event::Note(note(Step::C, 4, NoteValue::Whole))],
        );
        heavy.barline.kind = BarlineType::Heavy;

        let mut losses = LossReport::new();
        PrimusFormat
            .write_reporting(&score(vec![measure, heavy]), &mut losses)
            .unwrap();
        assert_eq!(losses.get("minor modes"), 1, "{losses}");
        assert_eq!(losses.get("repeat counts above two"), 1, "{losses}");
        assert_eq!(
            losses.get("heavy barlines, written as final"),
            1,
            "{losses}"
        );
        assert_eq!(
            losses.get("articulations without a PriMus symbol"),
            1,
            "{losses}"
        );
        assert_eq!(
            losses.get("ornaments without a PriMus symbol"),
            1,
            "{losses}"
        );
        assert_eq!(losses.get("shakes, written as short trills"), 1, "{losses}");
    }
}
