//! MuseScore plugin, on top of the [`guitarpro`] crate's `.mscz` support
//! (`read_mscz`/`write_mscz` plus its `model::optimized::LoadedScore`
//! object model - a different, richer model than the `model::legacy` one
//! `scores-format-guitarpro` uses for GP3/4/5).
//!
//! `guitarpro` does all MSCX parsing and writing; this plugin only maps
//! between its `LoadedScore` and [`Score`]. What round-trips:
//! - Pitch, duration (base note value + dots only - **tuplets are always
//!   dropped**, hard-coded `None` by the converter regardless of what's
//!   written), and ties (including a note tied to both neighbours, as
//!   `guitarpro`'s `TieType::Continue`).
//! - Grace notes, except on a rest: MuseScore can't hold those, so a voice
//!   of only grace notes keeps just the rest filling it.
//! - Multiple voices per measure.
//! - Parts on several staves (a piano's two), on reading: `guitarpro`'s
//!   converter reads a part's first staff only, so each further staff is
//!   handed to it as a part of its own and joined back (each staff's voices
//!   and clefs on it). A note moved to another staff (`<staffMove>`) stays
//!   on its voice's. MuseScore's writer has one staff per part, so a
//!   multi-staff part is written as one part per staff.
//! - Credits: subtitle, lyricist, arranger and copyright are read;
//!   copyright and lyricist are written.
//! - Short instrument names (`<shortName>`).
//! - Stringed instruments: the strings' tuning (`<StringData>`, lowest
//!   first) <-> [`Part::tuning`](scores_core::Part::tuning), each note's
//!   `<string>`/`<fret>` <-> [`Note::tab`](scores_core::Note::tab), and a
//!   tablature staff <-> [`Clef::Tab`](scores_core::Clef::Tab). Capos
//!   aren't kept.
//! - Tempo, time signature and key signature as a timeline with mid-file
//!   changes (`None` = unchanged since the previous measure, matching this
//!   model's own convention exactly). Key signatures are root+mode in
//!   MuseScore's model; modes beyond major/minor are folded into the
//!   circle-of-fifths count they'd produce (still the correct accidentals,
//!   just without the modal name - see [`convert`]).
//! - Plain repeat-open/repeat-close barlines, with a repeat count.
//! - Instruments: the part's General MIDI program and transposition, from
//!   which `guitarpro` picks MuseScore's instrument and playback sound.
//!   MuseScore stores sounding pitches and keys, so written pitches are
//!   transposed on write and back on read (a transposing staff's written
//!   key and spelling are `guitarpro`'s `<actualKey>`/`<tpc2>`).
//! - Drum parts: a part in a percussion clef is written as a drum set on a
//!   percussion staff, its notes as drum-map (General MIDI) pitches. A drum
//!   set reads back in a percussion clef, even where its staff has no
//!   clef of its own, and without a program.
//! - Clefs, including octave clefs (a double bass's bass clef with an 8
//!   below) and changes at a measure's start.
//! - Slurs (on a chord's first note) and noteheads.
//! - Dynamics (`<Dynamic><subtype>`; markings MuseScore has no subtype for
//!   use `other-dynamics` + text) and crescendo/diminuendo hairpins
//!   (`<Spanner type="HairPin">`, paired with a `Wedge::Stop` on the last
//!   note they cover, in the same voice - possibly across barlines).
//! - Articulations (`<Articulation>` symbols; falls/doits/plops/scoops as
//!   `<ChordLine>`, breath marks/caesuras as `<Breath>`), ornaments
//!   (`<Ornament>`, or MuseScore 3's `ornament*` articulation symbols;
//!   single-note tremolos as `<Tremolo>`) and fermatas (`<Fermata>`). The
//!   model stores these per note, MuseScore per chord: a chord's marks are
//!   merged on write and put on its first note on read. Delayed turns are
//!   written as plain turns (MuseScore has no delayed turn); wavy-line trills
//!   (a `Trill` spanner) aren't supported. Up-bow and down-bow technical
//!   marks are written as `articUpBowAbove`/`articDownBowAbove` articulation
//!   symbols and mapped back to [`Technical`](scores_core::Technical) on read.
//! - Grace notes (`<acciaccatura/>` with a slash, `<appoggiatura/>`,
//!   `<grace4/>`... without; written as `<acciaccatura/>` or
//!   `<appoggiatura/>`).
//! - Chord symbols (`<Harmony>` with `<root>`/`<base>` as tonal pitch
//!   classes and the [`scores_core::ChordKind`] suffix as `<name>`; N.C. as a
//!   root-less `N.C.`). Roman-numeral/Nashville harmony is skipped.
//! - 1st/2nd endings (`<Spanner type="Volta">`, spanning the ending's
//!   measures; `<endHookType>` 1 for a closed bracket, 0 for an open one).
//! - Barline style (`<BarLine><subtype>`; "tick"/"short" via MuseScore's
//!   span presets, no barline as an invisible one), per part.
//! - D.C./D.S./Coda/Segno/Fine/To Coda (`<Jump>`/`<Marker>`, any number
//!   per measure).
//!
//! Voltas and jumps/markers are system-wide in MuseScore: they're written
//! into the first staff only (from the first part that has the measure,
//! like repeats) and read back onto every part. A dynamic or hairpin on a
//! rest can't be represented by the model and is dropped on read. Only
//! MuseScore 4 files (`<museScore version="4.x">`) are accepted - the
//! `guitarpro` parser rejects older versions.
//!
//! What a conversion drops or approximates is reported, per occurrence,
//! through `read_reporting` (what `guitarpro`'s converter reports, under
//! its own names, plus what this plugin can't carry, such as tuplets,
//! lyrics, text directions, rehearsal marks within a measure, right-hand
//! and non-numeric fingerings, ottavas, pedal marks, glissandos,
//! arpeggios, cross-staff notes and church modes) and `write_reporting` (such as tuplets, stopped
//! marks and grace notes MuseScore can't attach to a rest).

mod convert;
mod read;
mod write;

use scores_core::{Format, FormatReader, FormatWriter, LossReport, Result, Score};

pub struct MuseScoreFormat;

impl FormatReader for MuseScoreFormat {
    fn read_reporting(&self, data: &[u8], losses: &mut LossReport) -> Result<Score> {
        read::read(data, losses)
    }
}

impl FormatWriter for MuseScoreFormat {
    fn write_reporting(&self, score: &Score, losses: &mut LossReport) -> Result<Vec<u8>> {
        write::write(score, losses)
    }
}

impl Format for MuseScoreFormat {
    fn id(&self) -> &'static str {
        "musescore"
    }

    fn name(&self) -> &'static str {
        "MuseScore"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["mscz"]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scores_core::{
        Articulation, BarlineType, ChordKind, ChordRoot, ChordSymbol, Clef, Direction, Duration,
        Dynamic, Ending, Event, Instrument, KeySignature, Measure, MeasureAttributes, Mode,
        Navigation, Note, NoteValue, Notehead, Ornament, Part, Pitch, Rest, Score, Slur, Step,
        Technical, Tempo, Tie, TimeSignature, Transposition, Voice, Wedge,
    };

    fn scale_score() -> Score {
        let notes = [Step::C, Step::D, Step::E, Step::F];
        let events = notes
            .iter()
            .map(|&step| {
                Event::Note(Note::new(
                    Pitch::new(step, 0, 4),
                    Duration::new(NoteValue::Quarter),
                    Tie::None,
                ))
            })
            .collect();

        Score {
            pieces: Vec::new(),
            credits: Default::default(),
            title: Some("Scale".to_string()),
            composer: Some("Anon.".to_string()),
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
    fn writes_a_parseable_mscz_file() {
        let bytes = MuseScoreFormat.write(&scale_score()).unwrap();
        assert_eq!(&bytes[0..2], b"PK"); // mscz is a zip archive
        guitarpro::read_mscz_bytes(&bytes).expect("guitarpro should parse what we wrote");
    }

    #[test]
    fn round_trips_pitches_and_durations() {
        let original = scale_score();
        let bytes = MuseScoreFormat.write(&original).unwrap();
        let reread = MuseScoreFormat.read(&bytes).unwrap();

        assert_eq!(reread.title, original.title);
        assert_eq!(reread.composer, original.composer);
        assert_eq!(reread.parts.len(), 1);
        assert_eq!(reread.parts[0].name, original.parts[0].name);

        let first_measure = &reread.parts[0].measures[0];
        assert_eq!(
            first_measure.attributes.time_signature,
            original.parts[0].measures[0].attributes.time_signature
        );
        assert_eq!(
            first_measure.attributes.key_signature,
            original.parts[0].measures[0].attributes.key_signature
        );
        assert_eq!(
            first_measure.attributes.tempo,
            original.parts[0].measures[0].attributes.tempo
        );

        let events = &first_measure.voices[0].events;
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
    fn ties_and_chords_round_trip() {
        let mut score = scale_score();
        score.parts[0].measures[0].voices[0].events = vec![
            Event::Chord(vec![
                Note::new(
                    Pitch::new(Step::C, 0, 3),
                    Duration::new(NoteValue::Half),
                    Tie::None,
                ),
                Note::new(
                    Pitch::new(Step::E, 0, 3),
                    Duration::new(NoteValue::Half),
                    Tie::None,
                ),
            ]),
            Event::Note(Note::new(
                Pitch::new(Step::G, 0, 3),
                Duration::new(NoteValue::Quarter),
                Tie::Start,
            )),
            Event::Note(Note::new(
                Pitch::new(Step::G, 0, 3),
                Duration::new(NoteValue::Quarter),
                Tie::Stop,
            )),
        ];

        let bytes = MuseScoreFormat.write(&score).unwrap();
        let reread = MuseScoreFormat.read(&bytes).unwrap();
        let events = &reread.parts[0].measures[0].voices[0].events;

        let Event::Chord(notes) = &events[0] else {
            panic!("expected a chord")
        };
        assert_eq!(notes.len(), 2);

        let Event::Note(start) = &events[1] else {
            panic!()
        };
        assert_eq!(start.tie, Tie::Start);
        let Event::Note(stop) = &events[2] else {
            panic!()
        };
        assert_eq!(stop.tie, Tie::Stop);
    }

    #[test]
    fn second_voice_round_trips() {
        let mut score = scale_score();
        let bass_events = vec![Event::Note(Note::new(
            Pitch::new(Step::C, 0, 3),
            Duration::new(NoteValue::Whole),
            Tie::None,
        ))];
        score.parts[0].measures[0].voices.push(Voice {
            staff: 0,
            number: 2,
            events: bass_events,
        });

        let bytes = MuseScoreFormat.write(&score).unwrap();
        let reread = MuseScoreFormat.read(&bytes).unwrap();
        let voices = &reread.parts[0].measures[0].voices;
        assert_eq!(voices.len(), 2);

        let voice2 = voices.iter().find(|v| v.number == 2).unwrap();
        let Event::Note(bass) = &voice2.events[0] else {
            panic!()
        };
        assert_eq!(bass.pitch.step, Step::C);
        assert_eq!(bass.pitch.octave, 3);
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

        let bytes = MuseScoreFormat.write(&score).unwrap();
        let reread = MuseScoreFormat.read(&bytes).unwrap();
        let measures = &reread.parts[0].measures;

        assert_eq!(measures.len(), 2);
        assert_eq!(measures[1].attributes.tempo, Some(Tempo { bpm: 90.0 }));
        assert_eq!(
            measures[1].attributes.time_signature,
            Some(TimeSignature::new(3, 4))
        );
        assert_eq!(measures[1].voices[0].events.len(), 3);
    }

    #[test]
    fn repeats_round_trip() {
        let mut score = scale_score();
        score.parts[0].measures[0].barline.repeat_start = true;
        score.parts[0].measures[0].barline.repeat_end = Some(3);

        let bytes = MuseScoreFormat.write(&score).unwrap();
        let reread = MuseScoreFormat.read(&bytes).unwrap();
        let barline = &reread.parts[0].measures[0].barline;

        assert!(barline.repeat_start);
        assert_eq!(barline.repeat_end, Some(3));
    }

    fn quarter(step: Step) -> Note {
        Note::new(
            Pitch::new(step, 0, 4),
            Duration::new(NoteValue::Quarter),
            Tie::None,
        )
    }

    /// `scale_score` padded to `count` identical 4/4 measures.
    fn score_with_measures(count: u32) -> Score {
        let mut score = scale_score();
        for number in 2..=count {
            let events = [Step::G, Step::A, Step::B, Step::C]
                .into_iter()
                .map(|s| Event::Note(quarter(s)))
                .collect();
            score.parts[0].measures.push(Measure::single_voice(
                number,
                MeasureAttributes::default(),
                events,
            ));
        }
        score
    }

    fn note_mut(score: &mut Score, measure: usize, index: usize) -> &mut Note {
        match &mut score.parts[0].measures[measure].voices[0].events[index] {
            Event::Note(note) => note,
            Event::Chord(notes) => &mut notes[0],
            Event::Rest(_) => panic!("expected a note"),
        }
    }

    fn note_at(score: &Score, measure: usize, index: usize) -> &Note {
        match &score.parts[0].measures[measure].voices[0].events[index] {
            Event::Note(note) => note,
            Event::Chord(notes) => &notes[0],
            Event::Rest(_) => panic!("expected a note"),
        }
    }

    fn note_at_mut(score: &mut Score, measure: usize, index: usize) -> &mut Note {
        match &mut score.parts[0].measures[measure].voices[0].events[index] {
            Event::Note(note) => note,
            Event::Chord(notes) => &mut notes[0],
            Event::Rest(_) => panic!("expected a note"),
        }
    }

    /// The archive's MSCX with each line trimmed and joined, so checks
    /// don't depend on indentation.
    fn compact_mscx(bytes: &[u8]) -> String {
        let xml = guitarpro::read_mscz_bytes(bytes).unwrap().mscx.raw_xml;
        xml.lines().map(str::trim).collect()
    }

    fn round_trip(score: &Score) -> Score {
        let bytes = MuseScoreFormat.write(score).unwrap();
        MuseScoreFormat.read(&bytes).unwrap()
    }

    /// Archives a hand-written MSCX document the way MuseScore would.
    fn mscz_from_mscx(xml: &str) -> Vec<u8> {
        let mscx = guitarpro::io::mscz::parse_mscx(xml).expect("fixture should parse");
        let container = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<container><rootfiles><rootfile full-path=\"score.mscx\"/></rootfiles></container>\n";
        let archive = guitarpro::MsczArchive {
            rootfiles: vec!["score.mscx".to_string()],
            entries: vec![
                guitarpro::MsczEntry {
                    path: "META-INF/container.xml".to_string(),
                    data: container.as_bytes().to_vec(),
                },
                guitarpro::MsczEntry {
                    path: "score.mscx".to_string(),
                    data: xml.as_bytes().to_vec(),
                },
            ],
        };
        guitarpro::write_mscz(&guitarpro::MsczFile { archive, mscx }).unwrap()
    }

    #[test]
    fn dynamics_and_hairpins_round_trip() {
        let mut score = score_with_measures(2);
        note_mut(&mut score, 0, 0).dynamic = Some(Dynamic::Mf);
        note_mut(&mut score, 0, 0).wedge = Some(Wedge::CrescendoStart);
        note_mut(&mut score, 0, 1).wedge = Some(Wedge::Stop);
        // Crosses the barline, and uses dynamics MuseScore has no subtype for.
        note_mut(&mut score, 0, 2).dynamic = Some(Dynamic::Sfzp);
        note_mut(&mut score, 0, 2).wedge = Some(Wedge::DiminuendoStart);
        note_mut(&mut score, 1, 1).wedge = Some(Wedge::Stop);
        note_mut(&mut score, 1, 2).dynamic = Some(Dynamic::Other("sempre p".into()));

        let reread = round_trip(&score);
        assert_eq!(note_at(&reread, 0, 0).dynamic, Some(Dynamic::Mf));
        assert_eq!(note_at(&reread, 0, 0).wedge, Some(Wedge::CrescendoStart));
        assert_eq!(note_at(&reread, 0, 1).wedge, Some(Wedge::Stop));
        assert_eq!(note_at(&reread, 0, 2).dynamic, Some(Dynamic::Sfzp));
        assert_eq!(note_at(&reread, 0, 2).wedge, Some(Wedge::DiminuendoStart));
        assert_eq!(note_at(&reread, 0, 3).wedge, None);
        assert_eq!(note_at(&reread, 1, 1).wedge, Some(Wedge::Stop));
        assert_eq!(
            note_at(&reread, 1, 2).dynamic,
            Some(Dynamic::Other("sempre p".into()))
        );
    }

    #[test]
    fn hairpin_locations_pair_up() {
        // MuseScore matches a spanner's start and end elements by their
        // relative locations, so they must agree with the actual positions.
        let mut score = score_with_measures(2);
        note_mut(&mut score, 0, 1).wedge = Some(Wedge::CrescendoStart);
        note_mut(&mut score, 1, 0).wedge = Some(Wedge::Stop);
        let bytes = MuseScoreFormat.write(&score).unwrap();
        let xml = compact_mscx(&bytes);
        // Start at beat 2 of bar 1, end after beat 1 of bar 2: +1 measure, +0.
        assert!(xml.contains("<next><location><measures>1</measures></location></next>"));
        assert!(xml.contains("<prev><location><measures>-1</measures></location></prev>"));
    }

    #[test]
    fn articulations_ornaments_and_fermata_round_trip() {
        let mut score = scale_score();
        {
            let events = &mut score.parts[0].measures[0].voices[0].events;
            events[3] = Event::Rest(Rest {
                fermata: true,
                ..Rest::new(Duration::new(NoteValue::Quarter))
            });
        }
        note_mut(&mut score, 0, 0).articulations = vec![
            Articulation::Staccato,
            Articulation::Accent,
            Articulation::StrongAccent,
            Articulation::Tenuto,
            Articulation::DetachedLegato,
            Articulation::Staccatissimo,
            Articulation::Spiccato,
            Articulation::Stress,
            Articulation::Unstress,
            Articulation::SoftAccent,
        ];
        note_mut(&mut score, 0, 1).ornaments = vec![
            Ornament::TrillMark,
            Ornament::Turn,
            Ornament::InvertedTurn,
            Ornament::VerticalTurn,
            Ornament::InvertedVerticalTurn,
            Ornament::Shake,
            Ornament::Mordent,
            Ornament::InvertedMordent,
            Ornament::Schleifer,
            Ornament::Haydn,
            Ornament::Tremolo(2),
        ];
        let third = note_mut(&mut score, 0, 2);
        third.fermata = true;
        third.articulations = vec![
            Articulation::Falloff,
            Articulation::Doit,
            Articulation::Plop,
            Articulation::Scoop,
            Articulation::Other("brassMuteClosed".into()),
            Articulation::BreathMark,
        ];

        let reread = round_trip(&score);
        let original = &score.parts[0].measures[0].voices[0].events;
        let events = &reread.parts[0].measures[0].voices[0].events;
        assert_eq!(events[0], original[0]);
        assert_eq!(events[1], original[1]);
        assert_eq!(events[2], original[2]);
        assert_eq!(events[3], original[3]);
    }

    #[test]
    fn grace_notes_round_trip() {
        let mut score = scale_score();
        let mut grace = Note::new(
            Pitch::new(Step::B, 0, 3),
            Duration::new(NoteValue::Eighth),
            Tie::None,
        );
        grace.grace = true;
        score.parts[0].measures[0].voices[0]
            .events
            .insert(0, Event::Note(grace.clone()));

        let reread = round_trip(&score);
        let events = &reread.parts[0].measures[0].voices[0].events;
        assert_eq!(events.len(), 5);
        assert_eq!(events[0], Event::Note(grace));
        assert!(!note_at(&reread, 0, 1).grace);
    }

    #[test]
    fn chord_symbols_round_trip() {
        let mut score = scale_score();
        let events = &mut score.parts[0].measures[0].voices[0].events;
        events[0].set_chord_symbol(Some(ChordSymbol {
            root: ChordRoot::new(Step::C, 0),
            kind: ChordKind::MinorSeventh,
            bass: Some(ChordRoot::new(Step::E, -1)),
        }));
        events[1] = Event::Chord(vec![quarter(Step::B), quarter(Step::D)]);
        events[1].set_chord_symbol(Some(ChordSymbol::new(
            ChordRoot::new(Step::B, -1),
            ChordKind::MajorSeventh,
        )));
        events[2].set_chord_symbol(Some(ChordSymbol::new(
            ChordRoot::new(Step::F, 1),
            ChordKind::Major,
        )));
        events[3] = Event::Rest(Rest::new(Duration::new(NoteValue::Quarter)));
        events[3].set_chord_symbol(Some(ChordSymbol::no_chord()));

        let reread = round_trip(&score);
        let original = &score.parts[0].measures[0].voices[0].events;
        let events = &reread.parts[0].measures[0].voices[0].events;
        for (a, b) in original.iter().zip(events) {
            assert_eq!(a.chord_symbol(), b.chord_symbol());
        }
    }

    #[test]
    fn voltas_round_trip() {
        let mut score = score_with_measures(5);
        let measures = &mut score.parts[0].measures;
        measures[0].barline.repeat_start = true;
        // A one-measure closed first ending, a two-measure open second
        // ending, then a one-measure closed ending on the last measure.
        measures[1].barline.repeat_end = Some(2);
        measures[1].barline.ending = Some(Ending {
            numbers: vec![1],
            measures: 1,
            closed: true,
        });
        measures[2].barline.ending = Some(Ending {
            numbers: vec![2, 3],
            measures: 2,
            closed: false,
        });
        measures[4].barline.ending = Some(Ending {
            numbers: vec![4],
            measures: 1,
            closed: true,
        });

        let reread = round_trip(&score);
        let endings: Vec<_> = reread.parts[0]
            .measures
            .iter()
            .map(|m| m.barline.ending.clone())
            .collect();
        let expected: Vec<_> = score.parts[0]
            .measures
            .iter()
            .map(|m| m.barline.ending.clone())
            .collect();
        assert_eq!(endings, expected);
    }

    #[test]
    fn barline_styles_round_trip() {
        let kinds = [
            BarlineType::Regular,
            BarlineType::Dotted,
            BarlineType::Dashed,
            BarlineType::Heavy,
            BarlineType::LightLight,
            BarlineType::LightHeavy,
            BarlineType::HeavyLight,
            BarlineType::HeavyHeavy,
            BarlineType::Tick,
            BarlineType::Short,
            BarlineType::NoBarline,
        ];
        let mut score = score_with_measures(kinds.len() as u32);
        for (measure, kind) in score.parts[0].measures.iter_mut().zip(kinds) {
            measure.barline.kind = kind;
        }
        let reread = round_trip(&score);
        let read_kinds: Vec<_> = reread.parts[0]
            .measures
            .iter()
            .map(|m| m.barline.kind)
            .collect();
        assert_eq!(read_kinds, kinds);
    }

    #[test]
    fn navigation_marks_round_trip() {
        let marks = [
            Navigation::Segno,
            Navigation::Coda,
            Navigation::DaCapo,
            Navigation::DaCapoAlFine,
            Navigation::DaCapoAlCoda,
            Navigation::DalSegno,
            Navigation::DalSegnoAlFine,
            Navigation::DalSegnoAlCoda,
            Navigation::Fine,
            Navigation::ToCoda,
        ];
        let mut score = score_with_measures(marks.len() as u32);
        for (measure, mark) in score.parts[0].measures.iter_mut().zip(marks) {
            measure.navigation = vec![mark];
        }
        let reread = round_trip(&score);
        let read_marks: Vec<_> = reread.parts[0]
            .measures
            .iter()
            .map(|m| m.navigation.clone())
            .collect();
        assert_eq!(read_marks, marks.map(|mark| vec![mark]));
    }

    #[test]
    fn several_navigation_marks_in_one_measure_round_trip() {
        let mut score = score_with_measures(2);
        score.parts[0].measures[0].navigation = vec![Navigation::Segno, Navigation::ToCoda];
        score.parts[0].measures[1].navigation = vec![Navigation::Coda, Navigation::Fine];
        let reread = round_trip(&score);
        let read_marks: Vec<_> = reread.parts[0]
            .measures
            .iter()
            .map(|m| m.navigation.clone())
            .collect();
        assert_eq!(
            read_marks,
            vec![
                vec![Navigation::Segno, Navigation::ToCoda],
                vec![Navigation::Coda, Navigation::Fine],
            ]
        );
    }

    const MUSESCORE_FIXTURE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<museScore version="4.20">
  <Score>
    <Division>480</Division>
    <metaTag name="workTitle">Fixture</metaTag>
    <Part id="1">
      <Staff id="1"><StaffType group="pitched"><name>stdNormal</name></StaffType></Staff>
      <trackName>Piano</trackName>
      <Instrument id="piano"><longName>Piano</longName></Instrument>
    </Part>
    <Staff id="1">
      <Measure>
        <Marker><style>repeat_left</style><text><sym>segno</sym></text><label>segno</label></Marker>
        <voice>
          <TimeSig><sigN>4</sigN><sigD>4</sigD></TimeSig>
          <Harmony><root>14</root><name>m7</name><base>11</base></Harmony>
          <Dynamic><subtype>pp</subtype><velocity>33</velocity></Dynamic>
          <Spanner type="HairPin">
            <HairPin><subtype>0</subtype></HairPin>
            <next><location><measures>1</measures></location></next>
          </Spanner>
          <Chord><acciaccatura/><durationType>eighth</durationType><Note><pitch>62</pitch><tpc>16</tpc></Note></Chord>
          <Chord>
            <durationType>half</durationType>
            <Articulation><subtype>articAccentStaccatoBelow</subtype></Articulation>
            <Articulation><subtype>ornamentMordentInverted</subtype></Articulation>
            <Note><pitch>60</pitch><tpc>14</tpc></Note>
          </Chord>
          <Breath><symbol>caesura</symbol></Breath>
          <Fermata><subtype>fermataAbove</subtype></Fermata>
          <Rest><durationType>half</durationType></Rest>
          <BarLine><subtype>double</subtype></BarLine>
        </voice>
      </Measure>
      <Measure>
        <voice>
          <Spanner type="HairPin"><prev><location><measures>-1</measures></location></prev></Spanner>
          <Spanner type="Volta">
            <Volta><endHookType>1</endHookType><beginText>1.</beginText><endings>1, 2</endings></Volta>
            <next><location><measures>1</measures></location></next>
          </Spanner>
          <Chord><durationType>whole</durationType><Ornament><subtype>ornamentTurn</subtype></Ornament><Note><pitch>64</pitch><tpc>18</tpc></Note></Chord>
        </voice>
      </Measure>
      <Measure>
        <Jump><text>D.S. al Fine</text><jumpTo>segno</jumpTo><playUntil>fine</playUntil><continueAt></continueAt></Jump>
        <voice>
          <Spanner type="Volta"><prev><location><measures>-1</measures></location></prev></Spanner>
          <Rest><durationType>measure</durationType></Rest>
        </voice>
      </Measure>
    </Staff>
  </Score>
</museScore>
"#;

    #[test]
    fn reads_musescore_markup() {
        let score = MuseScoreFormat
            .read(&mscz_from_mscx(MUSESCORE_FIXTURE))
            .unwrap();
        let measures = &score.parts[0].measures;
        assert_eq!(measures.len(), 3);
        assert_eq!(measures[0].navigation, vec![Navigation::Segno]);
        assert_eq!(measures[2].navigation, vec![Navigation::DalSegnoAlFine]);
        assert_eq!(measures[0].barline.kind, BarlineType::LightLight);
        assert_eq!(measures[1].barline.kind, BarlineType::Regular);
        // The volta's end element opens bar 3, so it covers bar 2 only.
        assert_eq!(
            measures[1].barline.ending,
            Some(Ending {
                numbers: vec![1, 2],
                measures: 1,
                closed: true,
            })
        );
        assert_eq!(measures[2].barline.ending, None);

        let events = &measures[0].voices[0].events;
        assert_eq!(events.len(), 3);
        let Event::Note(grace) = &events[0] else {
            panic!("expected the grace note")
        };
        assert!(grace.grace);
        assert_eq!(grace.duration.base, NoteValue::Eighth);

        // What's written before a grace chord belongs to its main chord's
        // segment.
        let Event::Note(main) = &events[1] else {
            panic!("expected a note")
        };
        assert!(!main.grace);
        assert_eq!(main.dynamic, Some(Dynamic::Pp));
        assert_eq!(main.wedge, Some(Wedge::CrescendoStart));
        assert_eq!(
            main.chord_symbol,
            Some(ChordSymbol {
                root: ChordRoot::new(Step::C, 0),
                kind: ChordKind::MinorSeventh,
                bass: Some(ChordRoot::new(Step::E, -1)),
            })
        );
        assert_eq!(
            main.articulations,
            vec![
                Articulation::Accent,
                Articulation::Staccato,
                Articulation::Caesura
            ]
        );
        assert_eq!(main.ornaments, vec![Ornament::InvertedMordent]);
        assert!(!main.fermata);

        let Event::Rest(rest) = &events[2] else {
            panic!("expected a rest")
        };
        assert!(rest.fermata);

        // The hairpin's end element opens bar 2, so it ends on bar 1's final
        // rest - which the model can't carry a wedge on - not on bar 2.
        let Event::Note(turn) = &measures[1].voices[0].events[0] else {
            panic!("expected a note")
        };
        assert_eq!(turn.ornaments, vec![Ornament::Turn]);
        assert_eq!(turn.wedge, None);
    }

    #[test]
    fn instruments_and_transpositions_round_trip() {
        let mut score = score_with_measures(2);
        let clarinet = Transposition {
            diatonic: -1,
            chromatic: -2,
        };
        score.parts[0].instrument = Instrument {
            midi_program: Some(71),
            transposition: clarinet,
        };
        // Written in D major: concert C major.
        score.parts[0].measures[0].attributes.key_signature = Some(KeySignature {
            fifths: 2,
            mode: Mode::Major,
        });
        note_mut(&mut score, 0, 0).pitch = Pitch::new(Step::F, 1, 4);

        let bytes = MuseScoreFormat.write(&score).unwrap();
        let xml = compact_mscx(&bytes);
        assert!(xml.contains("<Instrument id=\"bb-clarinet\">"));
        assert!(xml.contains("<instrumentId>wind.reed.clarinet.bflat</instrumentId>"));
        assert!(xml.contains("<program value=\"71\"/>"));
        assert!(xml.contains("<concertKey>0</concertKey><actualKey>2</actualKey>"));
        // Written F#4 sounds E4 (MIDI 64): tpc E = 18, F# = 20.
        assert!(xml.contains("<tpc>18</tpc><tpc2>20</tpc2>"));
        assert!(xml.contains("<pitch>64</pitch>"));

        let reread = MuseScoreFormat.read(&bytes).unwrap();
        assert_eq!(reread.parts[0].instrument, score.parts[0].instrument);
        assert_eq!(
            reread.parts[0].measures[0].attributes.key_signature,
            score.parts[0].measures[0].attributes.key_signature
        );
        assert_eq!(note_at(&reread, 0, 0).pitch, Pitch::new(Step::F, 1, 4));
        assert_eq!(note_at(&reread, 1, 0).pitch, Pitch::new(Step::G, 0, 4));
    }

    #[test]
    fn wrapped_keys_spell_notes_alike() {
        let mut score = score_with_measures(1);
        score.parts[0].instrument.transposition = Transposition {
            diatonic: -1,
            chromatic: -2,
        };
        // Written G-flat major sounds in E major, not F-flat major.
        score.parts[0].measures[0].attributes.key_signature = Some(KeySignature {
            fifths: -6,
            mode: Mode::Major,
        });
        note_mut(&mut score, 0, 0).pitch = Pitch::new(Step::G, -1, 4);

        let bytes = MuseScoreFormat.write(&score).unwrap();
        let xml = compact_mscx(&bytes);
        assert!(xml.contains("<concertKey>4</concertKey>"), "{xml}");
        // Sounding E4 (tpc 18), not F-flat (tpc 7).
        assert!(xml.contains("<pitch>64</pitch><tpc>18</tpc>"), "{xml}");

        // Read back as the enharmonic F-sharp major, notes and key alike.
        let reread = MuseScoreFormat.read(&bytes).unwrap();
        let key = reread.parts[0].measures[0].attributes.key_signature;
        assert_eq!(key.map(|k| k.fifths), Some(6));
        assert_eq!(note_at(&reread, 0, 0).pitch, Pitch::new(Step::F, 1, 4));
    }

    #[test]
    fn chord_marks_stay_on_the_first_note() {
        let mut score = scale_score();
        let mut root = quarter(Step::C);
        root.articulations = vec![Articulation::Staccato];
        root.fermata = true;
        score.parts[0].measures[0].voices[0].events[0] =
            Event::Chord(vec![root, quarter(Step::E), quarter(Step::G)]);

        let reread = round_trip(&score);
        let Event::Chord(notes) = &reread.parts[0].measures[0].voices[0].events[0] else {
            panic!("expected a chord")
        };
        assert_eq!(notes[0].articulations, [Articulation::Staccato]);
        assert!(notes[0].fermata);
        for note in &notes[1..] {
            assert!(note.articulations.is_empty() && !note.fermata);
        }
    }

    #[test]
    fn trailing_grace_notes_are_kept_and_lone_ones_dropped() {
        let mut score = scale_score();
        let mut grace = Note::new(
            Pitch::new(Step::B, 0, 4),
            Duration::new(NoteValue::Eighth),
            Tie::None,
        );
        grace.grace = true;
        let mut marked = grace.clone();
        marked.dynamic = Some(Dynamic::Pp);
        // After the last note, carrying a dynamic.
        score.parts[0].measures[0].voices[0]
            .events
            .push(Event::Note(marked));
        // A second voice of nothing but a grace note.
        score.parts[0].measures[0].voices.push(Voice {
            staff: 0,
            number: 2,
            events: vec![Event::Note(grace.clone())],
        });

        let reread = round_trip(&score);
        let voices = &reread.parts[0].measures[0].voices;
        let first = &voices[0].events;
        assert_eq!(first.len(), 5);
        assert!(matches!(&first[4], Event::Note(n) if n.grace));
        assert_eq!(note_at(&reread, 0, 3).dynamic, Some(Dynamic::Pp));

        // MuseScore can't attach grace notes to a rest, so a voice of
        // nothing but grace notes keeps only the rest filling it.
        let second = &voices[1].events;
        assert_eq!(second.len(), 1);
        assert!(matches!(&second[0], Event::Rest(r) if r.duration.quarter_length() == 4.0));
    }

    #[test]
    fn clefs_round_trip() {
        let mut score = score_with_measures(4);
        score.parts[0].measures[0].attributes.clef = Some(Clef::Bass);
        score.parts[0].measures[2].attributes.clef = Some(Clef::Tenor);
        // A double bass's: notes drawn an octave above their pitch.
        score.parts[0].measures[3].attributes.clef = Some(Clef::BassOctaveDown);
        let bytes = MuseScoreFormat.write(&score).unwrap();
        let xml = guitarpro::read_mscz_bytes(&bytes).unwrap().mscx.raw_xml;
        assert!(xml.contains("<defaultClef>F</defaultClef>"));
        assert!(xml.contains("<concertClefType>F8vb</concertClefType>"));

        let reread = MuseScoreFormat.read(&bytes).unwrap();
        let clefs: Vec<_> = reread.parts[0]
            .measures
            .iter()
            .map(|m| m.attributes.clef)
            .collect();
        assert_eq!(
            clefs,
            vec![
                Some(Clef::Bass),
                None,
                Some(Clef::Tenor),
                Some(Clef::BassOctaveDown)
            ]
        );
    }

    #[test]
    fn slurs_and_noteheads_round_trip() {
        let mut score = score_with_measures(2);
        note_mut(&mut score, 0, 0).slur = Slur::Start;
        note_mut(&mut score, 0, 2).slur = Slur::StopStart;
        note_mut(&mut score, 1, 1).slur = Slur::Stop;
        note_mut(&mut score, 0, 3).notehead = Notehead::Cross;

        let bytes = MuseScoreFormat.write(&score).unwrap();
        let xml = compact_mscx(&bytes);
        // MuseScore pairs a slur's ends by where the other chord starts.
        assert!(xml.contains("<next><location><fractions>1/2</fractions></location></next>"));
        assert!(xml.contains(
            "<next><location><measures>1</measures><fractions>-1/4</fractions></location></next>"
        ));

        let reread = round_trip(&score);
        let slurs: Vec<Slur> = (0..2)
            .flat_map(|m| (0..4).map(move |i| (m, i)))
            .map(|(m, i)| note_at(&reread, m, i).slur)
            .collect();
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
        assert_eq!(note_at(&reread, 0, 3).notehead, Notehead::Cross);
        assert_eq!(note_at(&reread, 0, 2).notehead, Notehead::Normal);
    }

    #[test]
    fn dots_precede_duration_types() {
        // MuseScore times a chord whose `<dots>` follows its
        // `<durationType>` as undotted.
        let mut score = scale_score();
        score.parts[0].measures[0].voices[0].events = vec![
            Event::Note(Note::new(
                Pitch::new(Step::C, 0, 4),
                Duration::dotted(NoteValue::Half, 1),
                Tie::None,
            )),
            Event::Rest(Rest::new(Duration::new(NoteValue::Quarter))),
        ];
        let bytes = MuseScoreFormat.write(&score).unwrap();
        let xml = compact_mscx(&bytes);
        assert!(xml.contains("<dots>1</dots><durationType>half</durationType>"));
        assert!(!xml.contains("</durationType><dots>"));
        let reread = MuseScoreFormat.read(&bytes).unwrap();
        assert_eq!(
            reread.parts[0].measures[0].voices[0].events[0].duration(),
            Duration::dotted(NoteValue::Half, 1)
        );
    }

    fn drum(midi: i32) -> Note {
        Note::new(
            Pitch::from_midi_number(midi, false),
            Duration::new(NoteValue::Quarter),
            Tie::None,
        )
    }

    /// Each event's MIDI numbers, a chord's sorted.
    fn keys(score: &Score, part: usize) -> Vec<Vec<i32>> {
        score.parts[part].measures[0].voices[0]
            .events
            .iter()
            .map(|e| match e {
                Event::Note(n) => vec![n.pitch.to_midi_number()],
                Event::Chord(notes) => {
                    let mut keys: Vec<i32> =
                        notes.iter().map(|n| n.pitch.to_midi_number()).collect();
                    keys.sort_unstable();
                    keys
                }
                Event::Rest(_) => Vec::new(),
            })
            .collect()
    }

    #[test]
    fn drum_parts_round_trip_on_drum_staves() {
        let mut score = scale_score();
        score.parts[0].instrument.midi_program = Some(73);
        let mut drums = score.parts[0].clone();
        drums.id = "P2".to_string();
        drums.name = Some("Drums".to_string());
        drums.instrument.midi_program = None;
        drums.measures[0].attributes.clef = Some(Clef::Percussion);
        // Bass drum, snare, bass drum + closed hi-hat, crash.
        drums.measures[0].voices[0].events = vec![
            Event::Note(drum(36)),
            Event::Note(drum(38)),
            Event::Chord(vec![drum(36), drum(42)]),
            Event::Note(drum(49)),
        ];
        score.parts.push(drums);

        let bytes = MuseScoreFormat.write(&score).unwrap();
        let mscx = compact_mscx(&bytes);
        assert!(
            mscx.contains("<StaffType group=\"percussion\"><name>perc5Line</name>"),
            "{mscx}"
        );
        assert!(mscx.contains("<Instrument id=\"drumset\">"), "{mscx}");
        assert!(
            mscx.contains("<instrumentId>drum.group.set</instrumentId>"),
            "{mscx}"
        );

        let back = MuseScoreFormat.read(&bytes).unwrap();
        assert_eq!(
            keys(&back, 1),
            vec![vec![36], vec![38], vec![36, 42], vec![49]]
        );
        assert_eq!(
            back.parts[1].measures[0].attributes.clef,
            Some(Clef::Percussion)
        );
        assert_eq!(back.parts[1].instrument.midi_program, None);
        assert_eq!(
            back.parts[0].measures[0].attributes.clef,
            Some(Clef::Treble)
        );
        assert_eq!(back.parts[0].instrument.midi_program, Some(73));
    }

    #[test]
    fn a_drum_staff_reads_as_percussion_without_its_clef() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<museScore version="4.20">
  <Score>
    <Division>480</Division>
    <Part id="1">
      <Staff id="1"><StaffType group="percussion"><name>perc5Line</name></StaffType></Staff>
      <trackName>Drumset</trackName>
      <Instrument id="drumset"><longName>Drumset</longName><instrumentId>drum.group.set</instrumentId></Instrument>
    </Part>
    <Staff id="1">
      <Measure>
        <voice>
          <TimeSig><sigN>4</sigN><sigD>4</sigD></TimeSig>
          <Chord><durationType>whole</durationType><Note><pitch>38</pitch><tpc>16</tpc></Note></Chord>
        </voice>
      </Measure>
    </Staff>
  </Score>
</museScore>
"#;
        let score = MuseScoreFormat.read(&mscz_from_mscx(xml)).unwrap();
        assert_eq!(
            score.parts[0].measures[0].attributes.clef,
            Some(Clef::Percussion)
        );
        assert_eq!(score.parts[0].instrument.midi_program, None);
        assert_eq!(note_at(&score, 0, 0).pitch.to_midi_number(), 38);
    }

    #[test]
    fn reports_what_the_converter_drops() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<museScore version="4.20">
  <Score>
    <Division>480</Division>
    <Part id="1">
      <Staff id="1"><StaffType group="pitched"><name>stdNormal</name></StaffType></Staff>
      <trackName>Cello</trackName>
      <Instrument id="violoncello"><longName>Cello</longName></Instrument>
    </Part>
    <Staff id="1">
      <Measure>
        <voice>
          <TimeSig><sigN>2</sigN><sigD>4</sigD></TimeSig>
          <Chord><durationType>quarter</durationType><Note><pitch>48</pitch><tpc>14</tpc></Note></Chord>
          <Clef><concertClefType>F</concertClefType><transposingClefType>F</transposingClefType></Clef>
          <Chord><durationType>quarter</durationType><Note><pitch>43</pitch><tpc>15</tpc></Note></Chord>
        </voice>
      </Measure>
    </Staff>
  </Score>
</museScore>
"#;
        let mut losses = LossReport::new();
        MuseScoreFormat
            .read_reporting(&mscz_from_mscx(xml), &mut losses)
            .unwrap();
        assert_eq!(losses.get("Clef (mid-measure)"), 1, "{losses}");
    }

    #[test]
    fn reads_fingerings_as_numbers() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<museScore version="4.20">
  <Score>
    <Division>480</Division>
    <Part id="1">
      <Staff id="1"><StaffType group="pitched"><name>stdNormal</name></StaffType></Staff>
      <trackName>Guitar</trackName>
      <Instrument id="guitar-nylon"><longName>Guitar</longName></Instrument>
    </Part>
    <Staff id="1">
      <Measure>
        <voice>
          <TimeSig><sigN>1</sigN><sigD>4</sigD></TimeSig>
          <Chord><durationType>quarter</durationType>
            <Note><pitch>60</pitch><tpc>14</tpc>
              <Fingering><text>3</text></Fingering>
              <Fingering><text>p</text></Fingering>
              <Fingering><style>guitar_fingering_rh</style><text>i</text></Fingering>
              <Fingering><style>guitar_fingering_lh</style><text>T</text></Fingering>
              <Fingering><style>String Number</style><text>2</text></Fingering>
              <Fingering><text>0</text></Fingering>
            </Note>
            <Fingering><text>1</text></Fingering>
          </Chord>
        </voice>
      </Measure>
    </Staff>
  </Score>
</museScore>
"#;
        let mut losses = LossReport::new();
        let score = MuseScoreFormat
            .read_reporting(&mscz_from_mscx(xml), &mut losses)
            .unwrap();
        // A plain 3, a left-hand thumb, a string number (in MuseScore 3's
        // style name), and a plain 0: an open string.
        assert_eq!(
            note_at(&score, 0, 0).technical,
            vec![
                Technical::Fingering(3),
                Technical::Fingering(0),
                Technical::StringNumber(2),
                Technical::OpenString,
            ]
        );
        // The one outside a note is dropped.
        assert_eq!(losses.get("fingerings"), 1, "{losses}");
        assert_eq!(losses.get("fingerings other than numbers"), 1, "{losses}");
        assert_eq!(losses.get("right-hand fingerings"), 1, "{losses}");
    }

    #[test]
    fn fingerings_string_numbers_and_open_strings_round_trip() {
        let mut score = score_with_measures(1);
        note_mut(&mut score, 0, 0).technical = vec![
            Technical::Fingering(0),
            Technical::Fingering(3),
            Technical::StringNumber(2),
            Technical::OpenString,
            Technical::Stopped,
        ];

        let (bytes, losses) = reported_write(&score);
        let xml = compact_mscx(&bytes);
        assert_eq!(losses.get("stopped marks"), 1, "{losses}");
        assert_eq!(losses.get("string numbers"), 0, "{losses}");
        assert_eq!(losses.get("open and stopped marks"), 0, "{losses}");
        let expected = "<Fingering><text>T</text></Fingering>\
             <Fingering><text>3</text></Fingering>\
             <Fingering><style>string_number</style><text>2</text></Fingering>\
             <Fingering><text>0</text></Fingering>";
        assert!(xml.contains(expected), "{xml}");
        let reread = MuseScoreFormat.read(&bytes).unwrap();
        assert_eq!(
            note_at(&reread, 0, 0).technical,
            vec![
                Technical::Fingering(0),
                Technical::Fingering(3),
                Technical::StringNumber(2),
                Technical::OpenString,
            ]
        );

        // On a guitar, fingers are its left hand's, and read back so.
        score.parts[0].tuning = [
            (Step::E, 4),
            (Step::B, 3),
            (Step::G, 3),
            (Step::D, 3),
            (Step::A, 2),
            (Step::E, 2),
        ]
        .into_iter()
        .map(|(step, octave)| Pitch::new(step, 0, octave))
        .collect();
        let bytes = MuseScoreFormat.write(&score).unwrap();
        let xml = compact_mscx(&bytes);
        assert!(
            xml.contains("<Fingering><style>guitar_fingering_lh</style><text>3</text></Fingering>"),
            "{xml}"
        );
        let reread = MuseScoreFormat.read(&bytes).unwrap();
        assert!(
            note_at(&reread, 0, 0)
                .technical
                .contains(&Technical::Fingering(3))
        );
    }

    fn reported_write(score: &Score) -> (Vec<u8>, LossReport) {
        let mut losses = LossReport::new();
        let bytes = MuseScoreFormat.write_reporting(score, &mut losses).unwrap();
        (bytes, losses)
    }

    fn reported_read(bytes: &[u8]) -> LossReport {
        let mut losses = LossReport::new();
        MuseScoreFormat.read_reporting(bytes, &mut losses).unwrap();
        losses
    }

    #[test]
    fn a_plain_score_loses_nothing() {
        let (bytes, losses) = reported_write(&score_with_measures(3));
        assert!(losses.is_empty(), "{losses}");
        let losses = reported_read(&bytes);
        assert!(losses.is_empty(), "{losses}");
    }

    #[test]
    fn reports_what_writing_drops() {
        let mut score = score_with_measures(2);
        let triplet = Duration {
            base: NoteValue::Eighth,
            dots: 0,
            tuplet: Some(scores_core::Tuplet {
                actual: 3,
                normal: 2,
            }),
        };
        let mut events: Vec<Event> = (0..6)
            .map(|_| {
                let mut note = quarter(Step::E);
                note.duration = triplet;
                Event::Note(note)
            })
            .collect();
        events.extend(score.parts[0].measures[0].voices[0].events.drain(2..));
        score.parts[0].measures[0].voices[0].events = events;
        note_mut(&mut score, 0, 0)
            .ornaments
            .push(Ornament::WavyLine);
        // A crescendo that never stops.
        note_mut(&mut score, 1, 0).wedge = Some(Wedge::CrescendoStart);
        // A second voice of nothing but a grace note.
        let mut grace = quarter(Step::B);
        grace.grace = true;
        score.parts[0].measures[1].voices.push(Voice {
            staff: 0,
            number: 2,
            events: vec![Event::Note(grace)],
        });

        let (_, losses) = reported_write(&score);
        assert_eq!(losses.get("tuplets"), 2, "{losses}");
        assert_eq!(losses.get("wavy lines"), 1, "{losses}");
        assert_eq!(losses.get("spans without an end"), 0, "{losses}");
        assert_eq!(
            losses.get("spans without an end, closed at the part's end"),
            1,
            "{losses}"
        );
        assert_eq!(losses.get("grace notes without a main note"), 1, "{losses}");
    }

    #[test]
    fn pairs_nested_and_voice_crossing_lines() {
        use scores_core::{LineStyle, Spanner, SpannerKind};
        let line = |style| SpannerKind::Line { style, text: None };
        let mut score = score_with_measures(2);
        // Nested lines: solid A over notes 1-4, dashed B inside over 2-3.
        note_mut(&mut score, 0, 0)
            .spanners
            .push(Spanner::start(line(LineStyle::Solid)));
        note_mut(&mut score, 0, 1)
            .spanners
            .push(Spanner::start(line(LineStyle::Dashed)));
        note_mut(&mut score, 0, 2)
            .spanners
            .push(Spanner::stop(line(LineStyle::Dashed)));
        note_mut(&mut score, 0, 3)
            .spanners
            .push(Spanner::stop(line(LineStyle::Solid)));
        // A line from voice 1 into voice 2.
        note_mut(&mut score, 1, 0)
            .spanners
            .push(Spanner::start(line(LineStyle::Solid)));
        let mut low = quarter(Step::C);
        low.duration = Duration::new(NoteValue::Whole);
        low.spanners.push(Spanner::stop(line(LineStyle::Solid)));
        score.parts[0].measures[1].voices.push(Voice {
            staff: 0,
            number: 2,
            events: vec![Event::Note(low)],
        });

        let (bytes, losses) = reported_write(&score);
        let xml = compact_mscx(&bytes);
        assert_eq!(losses.get("line ends without a start"), 0, "{losses}");
        assert_eq!(
            losses.get("spans without an end, closed at the part's end"),
            0,
            "{losses}"
        );
        let line = |style: &str, end: &str| {
            let hook = if style == "0" {
                "<endHookType>1</endHookType>"
            } else {
                ""
            };
            format!(
                "<TextLine><lineStyle>{style}</lineStyle>{hook}</TextLine>\
                 <next><location><fractions>{end}</fractions></location></next>"
            )
        };
        assert!(xml.contains(&line("0", "1/1")), "{xml}");
        assert!(xml.contains(&line("1", "1/2")), "{xml}");
        assert_eq!(xml.matches("<TextLine>").count(), 3, "{xml}");
    }

    #[test]
    fn a_one_note_line_leaves_another_voices_line() {
        use scores_core::{LineStyle, Spanner, SpannerKind};
        let line = || SpannerKind::Line {
            style: LineStyle::Solid,
            text: None,
        };
        let mut score = score_with_measures(1);
        // Voice 1: a line over the whole measure.
        note_mut(&mut score, 0, 0)
            .spanners
            .push(Spanner::start(line()));
        note_mut(&mut score, 0, 3)
            .spanners
            .push(Spanner::stop(line()));
        // Voice 2: a line on its second note alone.
        let mut one = quarter(Step::C);
        one.spanners = vec![Spanner::start(line()), Spanner::stop(line())];
        let mut rest = quarter(Step::C);
        rest.duration = Duration::new(NoteValue::Half);
        score.parts[0].measures[0].voices.push(Voice {
            staff: 0,
            number: 2,
            events: vec![
                Event::Note(quarter(Step::C)),
                Event::Note(one),
                Event::Note(rest),
            ],
        });

        let (bytes, losses) = reported_write(&score);
        let xml = compact_mscx(&bytes);
        assert!(losses.is_empty(), "{losses}");
        let line = |end: &str| {
            format!(
                "<TextLine><lineStyle>0</lineStyle><endHookType>1</endHookType></TextLine>\
                 <next><location><fractions>{end}</fractions></location></next>"
            )
        };
        assert!(xml.contains(&line("1/1")), "{xml}");
        assert!(xml.contains(&line("1/4")), "{xml}");
        assert!(!xml.contains("<voices>"), "{xml}");
    }

    #[test]
    fn pairs_lines_ending_where_others_start_and_across_voices() {
        use scores_core::{LineStyle, Spanner, SpannerKind};
        let line = |style| SpannerKind::Line { style, text: None };
        let mut score = score_with_measures(2);
        // A over notes 1-3; B from note 3 to 4, its start stored before
        // A's stop.
        note_mut(&mut score, 0, 0)
            .spanners
            .push(Spanner::start(line(LineStyle::Solid)));
        note_mut(&mut score, 0, 2).spanners = vec![
            Spanner::start(line(LineStyle::Solid)),
            Spanner::stop(line(LineStyle::Solid)),
        ];
        note_mut(&mut score, 0, 3)
            .spanners
            .push(Spanner::stop(line(LineStyle::Solid)));
        // Bar 2: a dashed line from voice 2 ending in voice 1, which is
        // built first.
        note_mut(&mut score, 1, 2)
            .spanners
            .push(Spanner::stop(line(LineStyle::Dashed)));
        let mut low = quarter(Step::C);
        low.duration = Duration::new(NoteValue::Whole);
        low.spanners.push(Spanner::start(line(LineStyle::Dashed)));
        score.parts[0].measures[1].voices.push(Voice {
            staff: 0,
            number: 2,
            events: vec![Event::Note(low)],
        });
        // Fingerings are written as printed, every one.
        let technical = &mut note_mut(&mut score, 1, 0).technical;
        technical.push(Technical::Fingering(6));
        technical.push(Technical::Fingering(3));
        // Two dotted lines starting on one note of a chord: two lines.
        let mut top = quarter(Step::E);
        top.spanners = vec![Spanner::start(line(LineStyle::Dotted)); 2];
        score.parts[0].measures[1].voices[0].events[3] = Event::Chord(vec![quarter(Step::C), top]);

        let (bytes, losses) = reported_write(&score);
        let xml = compact_mscx(&bytes);
        assert_eq!(losses.get("line ends without a start"), 0, "{losses}");
        // Only the two dotted lines run to the end.
        assert_eq!(
            losses.get("spans without an end, closed at the part's end"),
            2,
            "{losses}"
        );
        let line = |style: &str, end: &str| {
            let hook = if style == "0" {
                "<endHookType>1</endHookType>"
            } else {
                ""
            };
            format!(
                "<TextLine><lineStyle>{style}</lineStyle>{hook}</TextLine>\
                 <next><location><fractions>{end}</fractions></location></next>"
            )
        };
        assert!(xml.contains(&line("0", "3/4")), "{xml}");
        assert!(xml.contains(&line("0", "1/2")), "{xml}");
        // The dashed line ends a voice up, after beat 3.
        assert!(
            xml.contains(
                "<TextLine><lineStyle>1</lineStyle></TextLine><next><location>\
                 <voices>-1</voices><fractions>3/4</fractions></location></next>"
            ),
            "{xml}"
        );
        assert_eq!(xml.matches("<TextLine>").count(), 5, "{xml}");
        assert!(
            xml.contains("<Fingering><text>6</text></Fingering><Fingering><text>3</text>"),
            "{xml}"
        );
    }

    #[test]
    fn pairs_lines_in_time_order() {
        use scores_core::{LineStyle, Spanner, SpannerKind};
        let line = |style| SpannerKind::Line { style, text: None };
        let whole = |spanners| {
            let mut note = quarter(Step::C);
            note.duration = Duration::new(NoteValue::Whole);
            note.spanners = spanners;
            Event::Note(note)
        };
        let mut score = score_with_measures(4);
        // L1 from bar 1, note 1 to bar 2 beat 1 (ending in voice 2); L2
        // from bar 2 beat 3 into bar 3. Voice 1 is built first.
        note_mut(&mut score, 0, 0)
            .spanners
            .push(Spanner::start(line(LineStyle::Solid)));
        note_mut(&mut score, 1, 2)
            .spanners
            .push(Spanner::start(line(LineStyle::Solid)));
        score.parts[0].measures[1].voices.push(Voice {
            staff: 0,
            number: 2,
            events: vec![whole(vec![Spanner::stop(line(LineStyle::Solid))])],
        });
        note_mut(&mut score, 2, 0)
            .spanners
            .push(Spanner::stop(line(LineStyle::Solid)));
        // Bar 4: a line on one note; and a solid stop in voice 1 ends voice
        // 2's solid line, not voice 1's dashed one.
        note_mut(&mut score, 3, 0).spanners = vec![
            Spanner::stop(line(LineStyle::Solid)),
            Spanner::start(line(LineStyle::Solid)),
        ];
        note_mut(&mut score, 3, 0)
            .spanners
            .push(Spanner::start(line(LineStyle::Dashed)));
        note_mut(&mut score, 3, 3)
            .spanners
            .push(Spanner::stop(line(LineStyle::Dashed)));
        note_mut(&mut score, 3, 2)
            .spanners
            .push(Spanner::stop(line(LineStyle::Solid)));
        score.parts[0].measures[3].voices.push(Voice {
            staff: 0,
            number: 2,
            events: vec![whole(vec![Spanner::start(line(LineStyle::Solid))])],
        });

        let (bytes, losses) = reported_write(&score);
        let xml = compact_mscx(&bytes);
        assert!(losses.is_empty(), "{losses}");
        let starts = [
            // L1: to the end of voice 2's whole note in bar 2.
            "<lineStyle>0</lineStyle><endHookType>1</endHookType></TextLine><next><location><voices>1</voices>\
             <measures>1</measures><fractions>1/1</fractions>",
            // L2: from bar 2 beat 3 to after bar 3 beat 1.
            "<lineStyle>0</lineStyle><endHookType>1</endHookType></TextLine><next><location><measures>1</measures>\
             <fractions>-1/4</fractions>",
            // The line on one note.
            "<lineStyle>0</lineStyle><endHookType>1</endHookType></TextLine><next><location><fractions>1/4</fractions>",
            // The dashed line over bar 4.
            "<lineStyle>1</lineStyle></TextLine><next><location><fractions>1/1</fractions>",
            // Voice 2's line, ended in voice 1 after beat 3.
            "<lineStyle>0</lineStyle><endHookType>1</endHookType></TextLine><next><location><voices>-1</voices>\
             <fractions>3/4</fractions>",
        ];
        for start in starts {
            assert!(xml.contains(start), "{start}\n{xml}");
        }
        assert_eq!(xml.matches("<TextLine>").count(), 5, "{xml}");
    }

    #[test]
    fn reports_extra_voices_rehearsal_marks_and_breaths() {
        use scores_core::{LineStyle, Spanner, SpannerKind};
        let line = SpannerKind::Line {
            style: LineStyle::Solid,
            text: None,
        };
        let mut score = score_with_measures(3);
        // A second voice 1, whose line start isn't written: the stop
        // in bar 2 ends the first voice's line.
        note_mut(&mut score, 0, 0)
            .spanners
            .push(Spanner::start(line.clone()));
        let mut extra = score.parts[0].measures[0].voices[0].clone();
        if let Event::Note(note) = &mut extra.events[1] {
            note.spanners.push(Spanner::start(line.clone()));
        }
        score.parts[0].measures[0].voices.push(extra);
        note_mut(&mut score, 1, 0)
            .spanners
            .push(Spanner::stop(line.clone()));
        // Bar 3: an empty voice 1 before the real one, which is written
        // (with its mark) and no loss.
        let empty = Voice {
            staff: 0,
            number: 1,
            events: Vec::new(),
        };
        score.parts[0].measures[2].voices.insert(0, empty);
        score.parts[0].measures[2].rehearsal_mark = Some("C".into());
        // A breath mark and a caesura on a rest: one written.
        let mut rest = Rest::new(Duration::new(NoteValue::Quarter));
        rest.articulations = vec![Articulation::BreathMark, Articulation::Caesura];
        score.parts[0].measures[0].voices[0].events[3] = Event::Rest(rest);

        let (bytes, losses) = reported_write(&score);
        let xml = compact_mscx(&bytes);
        assert_eq!(losses.get("extra voices"), 1, "{losses}");
        assert_eq!(losses.get("line ends without a start"), 0, "{losses}");
        assert_eq!(
            losses.get("spans without an end, closed at the part's end"),
            0,
            "{losses}"
        );
        assert_eq!(xml.matches("<TextLine>").count(), 1, "{xml}");
        assert_eq!(losses.get("rehearsal marks"), 0, "{losses}");
        assert_eq!(xml.matches("<RehearsalMark>").count(), 1, "{xml}");
        // Bar 3's notes are written: 11 chords (bar 1 ends on a rest).
        assert_eq!(xml.matches("<Chord>").count(), 11, "{xml}");
        assert_eq!(
            losses.get("several breath marks on one rest (first kept)"),
            1,
            "{losses}"
        );
        assert_eq!(xml.matches("<Breath>").count(), 1, "{xml}");
    }

    #[test]
    fn pairs_lines_by_style_on_chords_and_to_the_end() {
        use scores_core::{LineStyle, Spanner, SpannerKind};
        let line = |style| SpannerKind::Line { style, text: None };
        let mut score = score_with_measures(3);
        // Bar 1: a solid line over notes 1-4, a dashed one on note 2 alone.
        note_mut(&mut score, 0, 0)
            .spanners
            .push(Spanner::start(line(LineStyle::Solid)));
        note_mut(&mut score, 0, 1).spanners = vec![
            Spanner::start(line(LineStyle::Dashed)),
            Spanner::stop(line(LineStyle::Dashed)),
        ];
        note_mut(&mut score, 0, 3)
            .spanners
            .push(Spanner::stop(line(LineStyle::Solid)));
        // Bar 2: a chord's solid line ended on two of three notes, with a
        // dashed line over notes 2-4 that the second stop mustn't end.
        let chord = |spanners: &[Option<Spanner>]| {
            Event::Chord(
                [Step::C, Step::E, Step::G]
                    .iter()
                    .zip(spanners)
                    .map(|(step, spanner)| {
                        let mut note = quarter(*step);
                        note.spanners.extend(spanner.clone());
                        note
                    })
                    .collect(),
            )
        };
        let start = Some(Spanner::start(line(LineStyle::Solid)));
        let stop = Some(Spanner::stop(line(LineStyle::Solid)));
        let events = &mut score.parts[0].measures[1].voices[0].events;
        events[0] = chord(&[start.clone(), start.clone(), start]);
        events[2] = chord(&[stop.clone(), stop, None]);
        note_mut(&mut score, 1, 1)
            .spanners
            .push(Spanner::start(line(LineStyle::Dashed)));
        note_mut(&mut score, 1, 3)
            .spanners
            .push(Spanner::stop(line(LineStyle::Dashed)));
        // A voice-2 line never ended, with no voice 2 in the last bar.
        let mut low = quarter(Step::C);
        low.duration = Duration::new(NoteValue::Whole);
        low.spanners.push(Spanner::start(line(LineStyle::Solid)));
        score.parts[0].measures[1].voices.push(Voice {
            staff: 0,
            number: 2,
            events: vec![Event::Note(low)],
        });

        let (bytes, losses) = reported_write(&score);
        let xml = compact_mscx(&bytes);
        assert_eq!(losses.get("line ends without a start"), 0, "{losses}");
        assert_eq!(losses.get("spans without an end"), 0, "{losses}");
        assert_eq!(
            losses.get("spans without an end, closed at the part's end"),
            1,
            "{losses}"
        );
        let starts = [
            // Bar 1: solid over the bar, dashed on note 2.
            "<lineStyle>0</lineStyle><endHookType>1</endHookType></TextLine><next><location><fractions>1/1</fractions>",
            "<lineStyle>1</lineStyle></TextLine><next><location><fractions>1/4</fractions>",
            // Bar 2: the chord's line and the dashed one, both 3 beats.
            "<lineStyle>0</lineStyle><endHookType>1</endHookType></TextLine><next><location><fractions>3/4</fractions>",
            "<lineStyle>1</lineStyle></TextLine><next><location><fractions>3/4</fractions>",
            // Voice 2's line, ended in voice 1 at the last bar's end.
            "<lineStyle>0</lineStyle><endHookType>1</endHookType></TextLine><next><location><voices>-1</voices>\
             <measures>1</measures><fractions>1/1</fractions>",
        ];
        for start in starts {
            assert!(xml.contains(start), "{start}\n{xml}");
        }
        assert_eq!(xml.matches("<TextLine>").count(), 5, "{xml}");
    }

    #[test]
    fn rehearsal_marks_go_on_the_voice_after_an_empty_one() {
        let mut score = score_with_measures(2);
        let mut second = score.parts[0].clone();
        second.id = "P2".into();
        second.measures[1].rehearsal_mark = Some("B".into());
        // Part 1's bar 2: an empty voice 1 before its notes' voice 1,
        // which is written and carries part 2's mark.
        let empty = Voice {
            staff: 0,
            number: 1,
            events: Vec::new(),
        };
        score.parts[0].measures[1].voices.insert(0, empty);
        score.parts.push(second);

        let (bytes, losses) = reported_write(&score);
        let xml = compact_mscx(&bytes);
        assert_eq!(losses.get("rehearsal marks"), 0, "{losses}");
        assert_eq!(xml.matches("<RehearsalMark>").count(), 1, "{xml}");
    }

    #[test]
    fn pairs_chord_lines_stops_on_long_notes_and_same_note_lines() {
        use scores_core::{LineStyle, Spanner, SpannerKind};
        let solid = SpannerKind::Line {
            style: LineStyle::Solid,
            text: None,
        };
        let mut score = score_with_measures(3);
        // Bar 1: two lines starting on two of a chord's three notes, both
        // ending on the same two notes of a later chord.
        let chord = |spanner: Option<Spanner>| {
            Event::Chord(
                [Step::C, Step::E, Step::G]
                    .iter()
                    .enumerate()
                    .map(|(i, step)| {
                        let mut note = quarter(*step);
                        note.spanners.extend(spanner.clone().filter(|_| i < 2));
                        note
                    })
                    .collect(),
            )
        };
        let events = &mut score.parts[0].measures[0].voices[0].events;
        events[0] = chord(Some(Spanner::start(solid.clone())));
        events[2] = chord(Some(Spanner::stop(solid.clone())));
        // Bar 2: a line from beat 2 in voice 1 to the end of voice 2's whole
        // note, which starts before it.
        note_mut(&mut score, 1, 1)
            .spanners
            .push(Spanner::start(solid.clone()));
        let mut low = quarter(Step::C);
        low.duration = Duration::new(NoteValue::Whole);
        low.spanners.push(Spanner::stop(solid.clone()));
        score.parts[0].measures[1].voices.push(Voice {
            staff: 0,
            number: 2,
            events: vec![Event::Note(low)],
        });
        // Bar 3: a start and stop of one style on note 2, inside a line of
        // that style, read as the line ending there and another starting:
        // without spanner ids it can't be told from a line on note 2 alone.
        note_mut(&mut score, 2, 0)
            .spanners
            .push(Spanner::start(solid.clone()));
        note_mut(&mut score, 2, 1).spanners =
            vec![Spanner::start(solid.clone()), Spanner::stop(solid.clone())];
        note_mut(&mut score, 2, 3)
            .spanners
            .push(Spanner::stop(solid.clone()));

        let (bytes, losses) = reported_write(&score);
        let xml = compact_mscx(&bytes);
        assert!(losses.is_empty(), "{losses}");
        let start = |end: &str| {
            format!(
                "<lineStyle>0</lineStyle><endHookType>1</endHookType></TextLine><next><location>{end}</location>"
            )
        };
        // Bar 1: both chord lines over three beats; bar 3's second line
        // (notes 2-4) is three beats too.
        let three_beats = start("<fractions>3/4</fractions>");
        assert_eq!(xml.matches(&three_beats).count(), 3, "{xml}");
        // Bar 2: from beat 2 to voice 2's end.
        assert!(
            xml.contains(&start("<voices>1</voices><fractions>3/4</fractions>")),
            "{xml}"
        );
        // Bar 3: notes 1-2 (then 2-4, above).
        assert!(xml.contains(&start("<fractions>1/2</fractions>")), "{xml}");
        assert_eq!(xml.matches("<TextLine>").count(), 5, "{xml}");
    }

    #[test]
    fn rehearsal_marks_key_voices_like_the_writer() {
        let mut score = score_with_measures(2);
        let mut second = score.parts[0].clone();
        second.id = "P2".into();
        second.measures[1].rehearsal_mark = Some("B".into());
        // Part 1's bar 2: an empty voice numbered 0, which voice 1 shares
        // its written voice with.
        let empty = Voice {
            staff: 0,
            number: 0,
            events: Vec::new(),
        };
        score.parts[0].measures[1].voices.insert(0, empty);
        score.parts.push(second);

        let (bytes, losses) = reported_write(&score);
        let xml = compact_mscx(&bytes);
        assert_eq!(losses.get("rehearsal marks"), 0, "{losses}");
        assert_eq!(xml.matches("<RehearsalMark>").count(), 1, "{xml}");
    }

    #[test]
    fn a_waiting_stop_leaves_a_line_starting_at_its_end() {
        use scores_core::{LineStyle, Spanner, SpannerKind};
        let solid = SpannerKind::Line {
            style: LineStyle::Solid,
            text: None,
        };
        let mut score = score_with_measures(1);
        // A stop with no line on note 2, then a line over notes 3-4.
        note_mut(&mut score, 0, 1)
            .spanners
            .push(Spanner::stop(solid.clone()));
        note_mut(&mut score, 0, 2)
            .spanners
            .push(Spanner::start(solid.clone()));
        note_mut(&mut score, 0, 3)
            .spanners
            .push(Spanner::stop(solid.clone()));

        let (bytes, losses) = reported_write(&score);
        let xml = compact_mscx(&bytes);
        assert_eq!(losses.get("line ends without a start"), 1, "{losses}");
        assert_eq!(xml.matches("<TextLine>").count(), 1, "{xml}");
        assert!(
            xml.contains(
                "<lineStyle>0</lineStyle><endHookType>1</endHookType></TextLine><next><location>\
                 <fractions>1/2</fractions>"
            ),
            "{xml}"
        );
    }

    #[test]
    fn lines_on_trailing_grace_notes_and_keyboard_fingerings() {
        use scores_core::{LineStyle, Spanner, SpannerKind};
        let solid = SpannerKind::Line {
            style: LineStyle::Solid,
            text: None,
        };
        let mut score = score_with_measures(2);
        // Bar 1 ends on a grace note starting a line; another line runs
        // over its last note. The grace note's line is paired after it.
        note_mut(&mut score, 0, 3)
            .spanners
            .push(Spanner::start(solid.clone()));
        let mut grace = quarter(Step::D);
        grace.grace = true;
        grace.spanners.push(Spanner::start(solid.clone()));
        score.parts[0].measures[0].voices[0]
            .events
            .push(Event::Note(grace));
        note_mut(&mut score, 0, 3)
            .spanners
            .push(Spanner::stop(solid.clone()));
        note_mut(&mut score, 1, 0)
            .spanners
            .push(Spanner::stop(solid.clone()));
        note_mut(&mut score, 1, 1)
            .technical
            .push(Technical::Fingering(5));

        let (bytes, losses) = reported_write(&score);
        let xml = compact_mscx(&bytes);
        assert_eq!(losses.get("line ends without a start"), 0, "{losses}");
        assert_eq!(
            losses.get(
                "lines starting on a grace note after a voice's last note, drawn from that note"
            ),
            1,
            "{losses}"
        );
        // The last note's own line, then the grace note's into bar 2
        // (drawn from beat 4).
        let line = |end: &str| {
            format!(
                "<lineStyle>0</lineStyle><endHookType>1</endHookType></TextLine><next><location>{end}</location>"
            )
        };
        assert!(xml.contains(&line("<fractions>1/4</fractions>")), "{xml}");
        assert!(
            xml.contains(&line("<measures>1</measures><fractions>-1/2</fractions>")),
            "{xml}"
        );
        assert!(xml.contains("<Fingering><text>5</text>"), "{xml}");
        // And read back as written.
        let reread = MuseScoreFormat.read(&bytes).unwrap();
        assert_eq!(
            note_at(&reread, 1, 1).technical,
            vec![Technical::Fingering(5)]
        );
    }

    #[test]
    fn a_stray_stop_leaves_another_voices_line() {
        use scores_core::{LineStyle, Spanner, SpannerKind};
        let solid = SpannerKind::Line {
            style: LineStyle::Solid,
            text: None,
        };
        let mut score = score_with_measures(1);
        // Voice 1: a stop with no start on beat 1. Voice 2: a line over
        // its whole note, starting on beat 1 too.
        note_mut(&mut score, 0, 0)
            .spanners
            .push(Spanner::stop(solid.clone()));
        let mut low = quarter(Step::C);
        low.duration = Duration::new(NoteValue::Whole);
        low.spanners = vec![Spanner::start(solid.clone()), Spanner::stop(solid)];
        score.parts[0].measures[0].voices.push(Voice {
            staff: 0,
            number: 2,
            events: vec![Event::Note(low)],
        });

        let (bytes, losses) = reported_write(&score);
        let xml = compact_mscx(&bytes);
        assert_eq!(losses.get("line ends without a start"), 1, "{losses}");
        assert_eq!(xml.matches("<TextLine>").count(), 1, "{xml}");
        assert!(
            xml.contains(
                "<lineStyle>0</lineStyle><endHookType>1</endHookType></TextLine><next><location>\
                 <fractions>1/1</fractions>"
            ),
            "{xml}"
        );
    }

    #[test]
    fn more_lines_than_writer_ids_are_each_reported_once() {
        use scores_core::{LineStyle, Spanner, SpannerKind};
        let solid = SpannerKind::Line {
            style: LineStyle::Solid,
            text: None,
        };
        let mut score = score_with_measures(1);
        // 300 lines over notes 1-2: the writer has ids for 255.
        note_mut(&mut score, 0, 0).spanners = vec![Spanner::start(solid.clone()); 300];
        note_mut(&mut score, 0, 1).spanners = vec![Spanner::stop(solid); 300];

        let (bytes, losses) = reported_write(&score);
        let xml = compact_mscx(&bytes);
        assert_eq!(losses.get("lines over 255 open at once"), 45, "{losses}");
        assert_eq!(losses.get("line ends without a start"), 0, "{losses}");
        assert_eq!(
            losses.get("spans without an end, closed at the part's end"),
            0,
            "{losses}"
        );
        assert_eq!(xml.matches("<TextLine>").count(), 255);
    }

    #[test]
    fn writes_both_staves_of_a_part() {
        let mut score = score_with_measures(1);
        let part = &mut score.parts[0];
        part.staves = 2;
        let mut lower = part.measures[0].voices[0].clone();
        lower.staff = 1;
        part.measures[0].voices.push(lower);

        let (bytes, losses) = reported_write(&score);
        assert_eq!(losses.get("extra voices"), 0, "{losses}");
        let reread = MuseScoreFormat.read(&bytes).unwrap();
        assert_eq!(reread.parts.len(), 1);
        assert_eq!(reread.parts[0].staves, 2);
        let staves: Vec<u8> = reread.parts[0].measures[0]
            .voices
            .iter()
            .filter(|v| !v.events.is_empty())
            .map(|v| v.staff)
            .collect();
        assert_eq!(staves, [0, 1]);
    }

    #[test]
    fn reads_rehearsal_marks_onto_every_part() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<museScore version="4.20">
  <Score>
    <Division>480</Division>
    <Part id="1">
      <Staff id="1"><StaffType group="pitched"><name>stdNormal</name></StaffType></Staff>
      <trackName>Flute</trackName>
      <Instrument id="flute"><longName>Flute</longName></Instrument>
    </Part>
    <Part id="2">
      <Staff id="2"><StaffType group="pitched"><name>stdNormal</name></StaffType></Staff>
      <trackName>Oboe</trackName>
      <Instrument id="oboe"><longName>Oboe</longName></Instrument>
    </Part>
    <Staff id="1">
      <Measure>
        <voice>
          <TimeSig><sigN>2</sigN><sigD>4</sigD></TimeSig>
          <RehearsalMark><text>A</text></RehearsalMark>
          <Chord><durationType>quarter</durationType><Note><pitch>72</pitch><tpc>14</tpc></Note></Chord>
          <Chord><durationType>quarter</durationType><Note><pitch>72</pitch><tpc>14</tpc></Note></Chord>
        </voice>
      </Measure>
      <Measure>
        <voice>
          <Chord><durationType>quarter</durationType><Note><pitch>72</pitch><tpc>14</tpc></Note></Chord>
          <RehearsalMark><text>B</text></RehearsalMark>
          <RehearsalMark><text>C</text></RehearsalMark>
          <Chord><durationType>quarter</durationType><Note><pitch>72</pitch><tpc>14</tpc></Note></Chord>
        </voice>
      </Measure>
    </Staff>
    <Staff id="2">
      <Measure>
        <voice>
          <TimeSig><sigN>2</sigN><sigD>4</sigD></TimeSig>
          <RehearsalMark><text>A</text></RehearsalMark>
          <Rest><durationType>measure</durationType><duration>2/4</duration></Rest>
        </voice>
      </Measure>
      <Measure>
        <voice>
          <Rest><durationType>measure</durationType><duration>2/4</duration></Rest>
        </voice>
      </Measure>
    </Staff>
  </Score>
</museScore>
"#;
        let mut losses = LossReport::new();
        let score = MuseScoreFormat
            .read_reporting(&mscz_from_mscx(xml), &mut losses)
            .unwrap();
        // Each measure's mark on both parts: "A" once (the second staff's
        // copy is the same mark), "B" moved to its measure's start.
        for part in &score.parts {
            let marks: Vec<_> = part
                .measures
                .iter()
                .map(|m| m.rehearsal_mark.as_deref())
                .collect();
            assert_eq!(marks, vec![Some("A"), Some("B")]);
        }
        assert_eq!(losses.get("rehearsal marks"), 0, "{losses}");
        assert_eq!(
            losses.get("rehearsal marks within a measure, moved to its start"),
            1,
            "{losses}"
        );
        assert_eq!(
            losses.get("several rehearsal marks in a measure (first kept)"),
            1,
            "{losses}"
        );

        // Written back once per measure, and read the same.
        let (bytes, losses) = reported_write(&score);
        assert!(losses.is_empty(), "{losses}");
        assert_eq!(compact_mscx(&bytes).matches("<RehearsalMark>").count(), 2);
        let reread = MuseScoreFormat.read(&bytes).unwrap();
        for part in &reread.parts {
            let marks: Vec<_> = part
                .measures
                .iter()
                .map(|m| m.rehearsal_mark.as_deref())
                .collect();
            assert_eq!(marks, vec![Some("A"), Some("B")]);
        }
    }

    #[test]
    fn writes_one_rehearsal_mark_from_any_part() {
        let mut score = score_with_measures(2);
        let mut second = score.parts[0].clone();
        second.id = "P2".into();
        second.measures[1].rehearsal_mark = Some("B".into());
        score.parts[0].measures[0].rehearsal_mark = Some("A".into());
        second.measures[0].rehearsal_mark = Some("Z".into());
        // The first part has nothing in bar 2 to put "B" on.
        score.parts[0].measures[1].voices[0].events.clear();
        score.parts.push(second);

        let (bytes, losses) = reported_write(&score);
        let xml = compact_mscx(&bytes);
        assert_eq!(xml.matches("<RehearsalMark>").count(), 2, "{xml}");
        assert_eq!(losses.get("rehearsal marks"), 0, "{losses}");
        assert!(xml.contains("<text>A</text>"), "{xml}");
        assert!(xml.contains("<text>B</text>"), "{xml}");
        assert_eq!(
            losses.get("rehearsal marks differing between parts"),
            1,
            "{losses}"
        );
    }

    #[test]
    fn writes_lines_fingerings_and_rehearsal_marks() {
        use scores_core::{LineStyle, Spanner, SpannerKind};
        let line = |style| SpannerKind::Line { style, text: None };
        let mut score = score_with_measures(2);
        // Overlapping lines: A over notes 1-3, B over notes 2-4.
        note_mut(&mut score, 0, 0)
            .spanners
            .push(Spanner::start(line(LineStyle::Solid)));
        note_mut(&mut score, 0, 1)
            .spanners
            .push(Spanner::start(line(LineStyle::Dashed)));
        note_mut(&mut score, 0, 2)
            .spanners
            .push(Spanner::stop(line(LineStyle::Solid)));
        note_mut(&mut score, 0, 3)
            .spanners
            .push(Spanner::stop(line(LineStyle::Dashed)));
        // A dotted line with a text, both approximated.
        note_mut(&mut score, 1, 0)
            .spanners
            .push(Spanner::start(SpannerKind::Line {
                style: LineStyle::Dotted,
                text: Some("rit.".into()),
            }));
        note_mut(&mut score, 1, 1)
            .spanners
            .push(Spanner::stop(line(LineStyle::Dotted)));
        let technical = &mut note_mut(&mut score, 1, 2).technical;
        technical.push(Technical::Fingering(3));
        technical.push(Technical::Fingering(1));
        note_mut(&mut score, 1, 1)
            .technical
            .push(Technical::Fingering(6));
        score.parts[0].measures[1].rehearsal_mark = Some("A".into());
        let mut rest = Rest::new(Duration::new(NoteValue::Quarter));
        rest.articulations = vec![Articulation::Accent, Articulation::BreathMark];
        score.parts[0].measures[1].voices[0].events[3] = Event::Rest(rest);
        let mut second = score.parts[0].clone();
        second.id = "P2".into();
        score.parts.push(second);

        let (bytes, losses) = reported_write(&score);
        let xml = compact_mscx(&bytes);
        assert_eq!(losses.get("line ends without a start"), 0, "{losses}");
        assert_eq!(
            losses.get("line ends closed a different style"),
            0,
            "{losses}"
        );
        assert_eq!(losses.get("spans without an end"), 0, "{losses}");
        assert_eq!(losses.get("line texts"), 2, "{losses}");
        assert_eq!(losses.get("dotted lines, written solid"), 2, "{losses}");
        assert_eq!(losses.get("articulations on rests"), 2, "{losses}");
        assert_eq!(xml.matches("<TextLine>").count(), 6, "{xml}");
        // A ends after note 3 of bar 1, B (starting a beat later) after note 4.
        let line = |style: &str| {
            let hook = if style == "0" {
                "<endHookType>1</endHookType>"
            } else {
                ""
            };
            format!(
                "<TextLine><lineStyle>{style}</lineStyle>{hook}</TextLine>\
                 <next><location><fractions>3/4</fractions></location></next>"
            )
        };
        assert!(xml.contains(&line("0")), "{xml}");
        assert!(xml.contains(&line("1")), "{xml}");
        assert_eq!(xml.matches("<RehearsalMark>").count(), 1, "{xml}");
        // Three fingerings, in both parts.
        assert_eq!(xml.matches("<Fingering>").count(), 6, "{xml}");
        assert_eq!(xml.matches("<Breath>").count(), 2, "{xml}");
    }

    #[test]
    fn reports_what_reading_drops() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<museScore version="4.20">
  <Score>
    <Division>480</Division>
    <metaTag name="workTitle">Song</metaTag>
    <metaTag name="translator">Someone</metaTag>
    <metaTag name="arranger"></metaTag>
    <Part id="1">
      <Staff id="1"><StaffType group="pitched"><name>stdNormal</name></StaffType></Staff>
      <trackName>Voice</trackName>
      <Instrument id="voice"><longName>Voice</longName></Instrument>
    </Part>
    <Staff id="1">
      <Measure>
        <voice>
          <TimeSig><sigN>2</sigN><sigD>4</sigD></TimeSig>
          <StaffText><text>dolce</text></StaffText>
          <Tuplet><normalNotes>2</normalNotes><actualNotes>3</actualNotes><baseNote>eighth</baseNote></Tuplet>
          <Chord><durationType>eighth</durationType><Note><pitch>60</pitch><tpc>14</tpc><head>large-arrow</head></Note><Lyrics><text>la</text></Lyrics></Chord>
          <Chord><durationType>eighth</durationType><Note><pitch>62</pitch><tpc>16</tpc></Note><Lyrics><text>la</text></Lyrics></Chord>
          <Chord><durationType>eighth</durationType><Note><pitch>64</pitch><tpc>18</tpc></Note></Chord>
          <endTuplet/>
          <Dynamic><subtype>p</subtype></Dynamic>
          <Rest><durationType>quarter</durationType></Rest>
        </voice>
      </Measure>
    </Staff>
  </Score>
</museScore>
"#;
        let losses = reported_read(&mscz_from_mscx(xml));
        assert_eq!(
            losses
                .get("credits beyond title, subtitle, composer, lyricist, arranger and copyright"),
            1,
            "{losses}"
        );
        assert_eq!(losses.get("tuplets"), 1, "{losses}");
        assert_eq!(losses.get("lyrics"), 2, "{losses}");
        assert_eq!(losses.get("text directions"), 1, "{losses}");
        assert_eq!(losses.get("noteheads"), 1, "{losses}");
        assert_eq!(losses.get("dynamics on rests"), 0, "{losses}");

        // A hairpin ending on a rest is now read.
        let losses = reported_read(&mscz_from_mscx(MUSESCORE_FIXTURE));
        assert_eq!(losses.get("hairpins on rests"), 0, "{losses}");
    }

    #[test]
    fn credits_short_names_tunings_and_tablature_round_trip() {
        let mut score = scale_score();
        score.credits.copyright = Some("(c) 2026".to_string());
        let part = &mut score.parts[0];
        part.short_name = Some("Gtr.".to_string());
        part.tuning = [
            (Step::E, 4),
            (Step::B, 3),
            (Step::G, 3),
            (Step::D, 3),
            (Step::A, 2),
            (Step::E, 2),
        ]
        .into_iter()
        .map(|(step, octave)| Pitch::new(step, 0, octave))
        .collect();
        part.measures[0].attributes.clef = Some(Clef::Tab);
        // C4 D4 E4 F4 on the B, B, D and D strings.
        for (index, (string, fret)) in [(2, 1), (2, 3), (4, 2), (4, 3)].into_iter().enumerate() {
            note_mut(&mut score, 0, index).tab = Some(scores_core::TabPosition { string, fret });
        }

        let (bytes, losses) = reported_write(&score);
        assert!(losses.is_empty(), "{losses}");
        let reread = MuseScoreFormat.read(&bytes).unwrap();
        assert_eq!(reread.credits, score.credits);
        assert_eq!(reread.parts[0].short_name, score.parts[0].short_name);
        assert_eq!(reread.parts[0].tuning, score.parts[0].tuning);
        assert_eq!(reread.parts[0].measures[0].attributes.clef, Some(Clef::Tab));
        for index in 0..4 {
            let (written, read) = (note_at(&score, 0, index), note_at(&reread, 0, index));
            assert_eq!(read.tab, written.tab);
            assert_eq!(read.pitch, written.pitch);
        }
    }

    #[test]
    fn grace_note_slashes_round_trip() {
        let mut score = scale_score();
        let mut grace = quarter(Step::B);
        grace.duration = Duration::new(NoteValue::Eighth);
        grace.grace = true;
        grace.grace_slash = true;
        score.parts[0].measures[0].voices[0]
            .events
            .insert(0, Event::Note(grace));
        let reread = round_trip(&score);
        let read = note_at(&reread, 0, 0);
        assert!(read.grace && read.grace_slash);
    }

    #[test]
    fn reports_credits_and_capos_it_cant_write() {
        let mut score = scale_score();
        score.credits.subtitle = Some("Live".to_string());
        score.credits.lyricist = Some("A. Poet".to_string());
        score.parts[0].tuning = vec![Pitch::new(Step::E, 0, 4)];
        score.parts[0].capo = 2;
        let (_, losses) = reported_write(&score);
        assert_eq!(losses.get("subtitles"), 1, "{losses}");
        assert_eq!(losses.get("lyricists"), 0, "{losses}");
        assert_eq!(losses.get("capos"), 1, "{losses}");
    }

    #[test]
    fn reads_a_part_on_several_staves() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<museScore version="4.20">
  <Score>
    <Division>480</Division>
    <metaTag name="workTitle">Song</metaTag>
    <metaTag name="subtitle">For piano</metaTag>
    <metaTag name="lyricist">A. Poet</metaTag>
    <metaTag name="arranger">B. Arranger</metaTag>
    <Part id="1">
      <Staff id="1"><StaffType group="pitched"><name>stdNormal</name></StaffType></Staff>
      <Staff id="2"><StaffType group="pitched"><name>stdNormal</name></StaffType><defaultClef>F</defaultClef></Staff>
      <trackName>Piano</trackName>
      <Instrument id="piano"><longName>Piano</longName><shortName>Pno.</shortName></Instrument>
    </Part>
    <Part id="2">
      <Staff id="3"><StaffType group="pitched"><name>stdNormal</name></StaffType></Staff>
      <trackName>Flute</trackName>
      <Instrument id="flute"><longName>Flute</longName></Instrument>
    </Part>
    <Staff id="1">
      <Measure>
        <voice>
          <TimeSig><sigN>2</sigN><sigD>4</sigD></TimeSig>
          <Chord><durationType>half</durationType><Note><pitch>72</pitch><tpc>14</tpc></Note></Chord>
        </voice>
      </Measure>
    </Staff>
    <Staff id="2">
      <Measure>
        <voice>
          <TimeSig><sigN>2</sigN><sigD>4</sigD></TimeSig>
          <Chord><durationType>quarter</durationType><Note><pitch>48</pitch><tpc>14</tpc></Note></Chord>
          <Chord><staffMove>-1</staffMove><durationType>quarter</durationType><Note><pitch>67</pitch><tpc>15</tpc></Note></Chord>
        </voice>
      </Measure>
    </Staff>
    <Staff id="3">
      <Measure>
        <voice>
          <TimeSig><sigN>2</sigN><sigD>4</sigD></TimeSig>
          <Chord><durationType>half</durationType><Note><pitch>79</pitch><tpc>15</tpc></Note></Chord>
        </voice>
      </Measure>
    </Staff>
  </Score>
</museScore>
"#;
        let mut losses = LossReport::new();
        let score = MuseScoreFormat
            .read_reporting(&mscz_from_mscx(xml), &mut losses)
            .unwrap();
        assert_eq!(losses.get("cross-staff notes"), 1, "{losses}");
        assert_eq!(score.credits.subtitle.as_deref(), Some("For piano"));
        assert_eq!(score.credits.lyricist.as_deref(), Some("A. Poet"));
        assert_eq!(score.credits.arranger.as_deref(), Some("B. Arranger"));
        assert_eq!(score.parts.len(), 2);
        let piano = &score.parts[0];
        assert_eq!(piano.staves, 2);
        assert_eq!(piano.name.as_deref(), Some("Piano"));
        assert_eq!(piano.short_name.as_deref(), Some("Pno."));
        let measure = &piano.measures[0];
        assert_eq!(measure.attributes.clef, Some(Clef::Treble));
        assert_eq!(measure.attributes.clef_of(1), Some(Clef::Bass));
        let staves: Vec<(u8, u8, usize)> = measure
            .voices
            .iter()
            .map(|v| (v.number, v.staff, v.events.len()))
            .collect();
        assert_eq!(staves, vec![(1, 0, 1), (2, 1, 2)]);
        assert_eq!(score.parts[1].id, "P2");
        assert_eq!(score.parts[1].name.as_deref(), Some("Flute"));
        assert_eq!(score.parts[1].staves, 1);
    }

    #[test]
    fn a_linked_tablature_staff_is_not_read_twice() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<museScore version="4.20">
  <Score>
    <Division>480</Division>
    <Part id="1">
      <Staff id="1"><StaffType group="pitched"><name>stdNormal</name></StaffType></Staff>
      <Staff id="2"><StaffType group="tablature"><name>tab6StrCommon</name></StaffType></Staff>
      <trackName>Guitar</trackName>
      <Instrument id="guitar"><longName>Guitar</longName></Instrument>
    </Part>
    <Staff id="1">
      <Measure>
        <voice>
          <TimeSig><sigN>2</sigN><sigD>4</sigD></TimeSig>
          <Chord><durationType>half</durationType><Note><pitch>64</pitch><tpc>18</tpc></Note></Chord>
        </voice>
      </Measure>
    </Staff>
    <Staff id="2">
      <Measure>
        <voice>
          <TimeSig><sigN>2</sigN><sigD>4</sigD></TimeSig>
          <Chord><durationType>half</durationType><Note><pitch>64</pitch><tpc>18</tpc></Note></Chord>
        </voice>
      </Measure>
    </Staff>
  </Score>
</museScore>
"#;
        let score = MuseScoreFormat.read(&mscz_from_mscx(xml)).unwrap();
        let guitar = &score.parts[0];
        assert_eq!(guitar.staves, 1);
        let voices = &guitar.measures[0].voices;
        assert_eq!(voices.len(), 1);
        assert_eq!(voices[0].events.len(), 1);
    }

    #[test]
    fn lyricist_round_trips() {
        let mut score = scale_score();
        score.credits.lyricist = Some("A. Poet".to_string());
        let reread = round_trip(&score);
        assert_eq!(reread.credits.lyricist, Some("A. Poet".to_string()));
    }

    #[test]
    fn bowing_marks_round_trip() {
        let mut score = scale_score();
        note_at_mut(&mut score, 0, 0)
            .technical
            .push(Technical::UpBow);
        note_at_mut(&mut score, 0, 1)
            .technical
            .push(Technical::DownBow);
        let reread = round_trip(&score);
        assert_eq!(note_at(&reread, 0, 0).technical, vec![Technical::UpBow]);
        assert_eq!(note_at(&reread, 0, 1).technical, vec![Technical::DownBow]);
        assert!(
            !note_at(&reread, 0, 0)
                .articulations
                .iter()
                .any(|a| matches!(a, Articulation::Other(_))),
            "bowing should be in technical, not articulations"
        );
    }

    #[test]
    fn directions_are_written_without_loss() {
        let mut score = scale_score();
        score.parts[0].measures[0].directions.push(Direction {
            position: 0.0,
            text: "dolce".to_string(),
            placement: scores_core::Placement::Above,
            staff: 0,
        });
        let (bytes, losses) = reported_write(&score);
        assert_eq!(losses.get("text directions"), 0, "{losses}");
        let mscx = compact_mscx(&bytes);
        assert!(mscx.contains("dolce"), "StaffText should appear in MSCX");
    }
}
