//! MusicXML plugin, built on the [`musicxml`] crate (a complete
//! implementation of the MusicXML 4.0 element tree) for parsing/serializing
//! the XML itself; this module only maps between its `ScorePartwise` tree
//! and our own [`scores_core::Score`].
//!
//! Mapped in both directions:
//! - Multiple simultaneous voices, via `<backup>` between them.
//! - Primary beams (`<beam number="1">`) and stem directions.
//! - Parts on several staves (`<staves>`, `<staff>`, numbered clefs):
//!   each voice on the staff of its first note, notes on another staff
//!   as cross-staff notes.
//! - Grace notes via `<grace>` (no `<duration>` element, matching the spec -
//!   they borrow no real time); their `<type>`/`<dot>` give the notated value.
//! - Dynamics and wedges (hairpins) via `<direction><direction-type>`;
//!   dynamics written as a note `<notations><dynamics>` are read too.
//! - Articulations, ornaments and fermata (on notes and rests) via
//!   `<notations>`.
//! - Chord symbols via `<harmony>` (root, kind, bass) placed before the
//!   note/rest they sit over; every `kind-value` with a [`scores_core::ChordKind`]
//!   equivalent maps directly, "N.C." is kind `none`, and anything else is
//!   kind `other` with the suffix as its `text` attribute.
//! - Tempo via `<sound tempo="...">`.
//! - Credits: composer, lyricist and arranger as `<creator>`s, copyright
//!   as `<rights>`, the subtitle as a `<credit>` of type `subtitle`; part
//!   abbreviations and MIDI programs (`<midi-instrument>`).
//! - Lyrics (`<lyric>` by verse number, with syllabic and extenders; verse
//!   labels have no place), slurs (with dotted/dashed line types; one level
//!   per note), noteheads, grace-note slashes, cue notes and rests.
//! - Text directions (`<words>`, at their position, placement and staff)
//!   and rehearsal marks.
//! - Technical marks (bowings, harmonics, open and stopped, fingerings,
//!   string numbers), tablature string and fret, arpeggios, glissandos
//!   (slides read as them), two-note tremolos (`<tremolo type="start">` /
//!   `stop`, drawn at twice their value with a 2:1 time modification),
//!   ottavas (`<octave-shift>`), sustain pedal (with changes) and lines
//!   (`<dashes>`, `<bracket>`, with their words as the line's text): starts
//!   are written before their note, stops after it.
//! - Time signature symbols (common, cut, single number) and composite
//!   meters (`3+2` over one beat type, or several beats/beat-type pairs);
//!   clef changes partway through a measure; a stringed instrument's tuning
//!   and capo (`<staff-details>`).
//! - A transposing part's interval via `<transpose>` in its first
//!   measure's `<attributes>` (whole octaves as `<octave-change>`); notes
//!   and keys stay written. Only a part's first `<transpose>` is read.
//! - Barline style (`<bar-style>`), repeats (`<repeat>`) and 1st/2nd endings
//!   (`<ending>`, started on the left barline of the bracket's first measure
//!   and stopped - `stop` if closed, `discontinue` if open - on the right
//!   barline of its last; an unstopped bracket reads as open up to the end
//!   of the part).
//! - Segno/Coda/D.C./D.S./Fine/To Coda as a `<direction>` carrying both a
//!   visible mark (`<segno>`/`<coda>` or `<words>`) and a `<sound>` with
//!   `segno`/`coda`/`dacapo`/`dalsegno`/`fine`/`tocoda`; on reading, any one of
//!   these is enough (plain `<words>` such as "D.S. al Fine" are recognized).
//!   Each of a measure's navigation marks is its own `<direction>`.
//!
//! Not modeled:
//! - Only traditional (fifths-based) key signatures are supported;
//!   non-traditional ones default to C major.
//! - Unpitched percussion notes are read as rests of the same duration;
//!   cue notes lose their ties (MusicXML's cue notes have none).
//! - A score is one piece: further [`scores_core::Score::pieces`] are lost.
//! - Accidental *display* is not tracked separately from the pitch's
//!   `alter` semitone value.
//! - Articulation/ornament shapes and spans aren't tracked: breath marks and
//!   caesuras are written with the default glyph, a `WavyLine` as a trill
//!   line starting and stopping on its note (only a line's start is read),
//!   and `Tremolo` as a single-note tremolo.
//! - Dynamics before a rest (they move to the next
//!   note), and chord symbols over a grace note or a non-first chord note
//!   (they move to the next real event / the chord's first note) are lost.
//! - Harmony: only the first harmony-chord of a stacked `<harmony>` is used;
//!   Roman-numeral (`<numeral>`/`<function>`) harmonies, inversions and frame
//!   diagrams are ignored; `<degree>` alterations are read by folding them
//!   into the suffix text (`7` + flat 9 -> `7b9`) but never written.
//!
//! What a conversion drops or approximates (verse labels, nested slurs,
//! work titles, ...) is counted per occurrence in the
//! [`LossReport`] passed to `read_reporting`/`write_reporting`.

mod read;
mod write;

use scores_core::{Format, FormatReader, FormatWriter, LossReport, Result, Score};

pub struct MusicXmlFormat;

impl FormatReader for MusicXmlFormat {
    fn read_reporting(&self, data: &[u8], losses: &mut LossReport) -> Result<Score> {
        read::read(data, losses)
    }
}

impl FormatWriter for MusicXmlFormat {
    fn write_reporting(&self, score: &Score, losses: &mut LossReport) -> Result<Vec<u8>> {
        write::write(score, losses)
    }
}

impl Format for MusicXmlFormat {
    fn id(&self) -> &'static str {
        "musicxml"
    }

    fn name(&self) -> &'static str {
        "MusicXML"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["musicxml", "xml", "mxl"]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scores_core::Duration;
    use scores_core::{
        Articulation, Barline, BarlineType, ChordKind, ChordRoot, ChordSymbol, Clef, Dynamic,
        Ending, Event, KeySignature, Measure, MeasureAttributes, Mode, Navigation, Note, NoteValue,
        Ornament, Part, Pitch, Rest, Score, Step, Tempo, Tie, TimeSignature, Transposition, Voice,
        Wedge,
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
                        clef: Some(Clef::Treble),
                        tempo: None,
                    },
                    events,
                )],
                instrument: Default::default(),
            }],
        }
    }

    #[test]
    fn writes_well_formed_xml() {
        let bytes = MusicXmlFormat.write(&scale_score()).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains("<score-partwise"));
        assert!(text.contains("<movement-title>Scale</movement-title>"));
    }

    #[test]
    fn round_trips_pitches_durations_and_metadata() {
        let original = scale_score();
        let bytes = MusicXmlFormat.write(&original).unwrap();
        let reread = MusicXmlFormat.read(&bytes).unwrap();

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

        for (a, b) in original.parts[0].measures[0].voices[0]
            .events
            .iter()
            .zip(&first_measure.voices[0].events)
        {
            let (Event::Note(a), Event::Note(b)) = (a, b) else {
                panic!()
            };
            assert_eq!(a.pitch, b.pitch);
            assert_eq!(a.duration.quarter_length(), b.duration.quarter_length());
        }
    }

    #[test]
    fn round_trips_chords_ties_and_tuplets() {
        let mut score = scale_score();
        score.parts[0].measures[0].voices[0].events = vec![
            Event::Chord(vec![
                Note::new(
                    Pitch::new(Step::C, 0, 4),
                    Duration::new(NoteValue::Half),
                    Tie::None,
                ),
                Note::new(
                    Pitch::new(Step::E, 0, 4),
                    Duration::new(NoteValue::Half),
                    Tie::None,
                ),
            ]),
            Event::Note(Note::new(
                Pitch::new(Step::G, 0, 4),
                Duration::new(NoteValue::Quarter),
                Tie::Start,
            )),
            Event::Note(Note::new(
                Pitch::new(Step::G, 0, 4),
                Duration::new(NoteValue::Quarter),
                Tie::Stop,
            )),
        ];

        let bytes = MusicXmlFormat.write(&score).unwrap();
        let reread = MusicXmlFormat.read(&bytes).unwrap();
        let events = &reread.parts[0].measures[0].voices[0].events;

        let Event::Chord(notes) = &events[0] else {
            panic!("expected a chord")
        };
        assert_eq!(notes.len(), 2);

        let Event::Note(tied_start) = &events[1] else {
            panic!()
        };
        assert_eq!(tied_start.tie, Tie::Start);
        let Event::Note(tied_stop) = &events[2] else {
            panic!()
        };
        assert_eq!(tied_stop.tie, Tie::Stop);
    }

    #[test]
    fn multiple_voices_round_trip_independently() {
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

        let bytes = MusicXmlFormat.write(&score).unwrap();
        let reread = MusicXmlFormat.read(&bytes).unwrap();
        let voices = &reread.parts[0].measures[0].voices;
        assert_eq!(voices.len(), 2);

        let voice1 = voices.iter().find(|v| v.number == 1).unwrap();
        assert_eq!(voice1.events.len(), 4);
        let voice2 = voices.iter().find(|v| v.number == 2).unwrap();
        let Event::Note(bass) = &voice2.events[0] else {
            panic!()
        };
        assert_eq!(bass.pitch.step, Step::C);
        assert_eq!(bass.pitch.octave, 3);
    }

    #[test]
    fn grace_note_borrows_no_time() {
        let mut score = scale_score();
        let mut grace = Note::new(
            Pitch::new(Step::B, 0, 4),
            Duration::new(NoteValue::Eighth),
            Tie::None,
        );
        grace.grace = true;
        score.parts[0].measures[0].voices[0]
            .events
            .insert(0, Event::Note(grace));

        let bytes = MusicXmlFormat.write(&score).unwrap();
        let reread = MusicXmlFormat.read(&bytes).unwrap();
        let events = &reread.parts[0].measures[0].voices[0].events;

        assert_eq!(events.len(), 5);
        let Event::Note(first) = &events[0] else {
            panic!()
        };
        assert!(first.grace);
        assert_eq!(first.pitch.step, Step::B);
    }

    #[test]
    fn dynamics_and_wedge_round_trip() {
        let mut score = scale_score();
        {
            let Event::Note(note) = &mut score.parts[0].measures[0].voices[0].events[0] else {
                panic!()
            };
            note.dynamic = Some(Dynamic::Mf);
            note.wedge = Some(Wedge::CrescendoStart);
        }
        {
            let Event::Note(note) = &mut score.parts[0].measures[0].voices[0].events[3] else {
                panic!()
            };
            note.wedge = Some(Wedge::Stop);
        }

        let bytes = MusicXmlFormat.write(&score).unwrap();
        let reread = MusicXmlFormat.read(&bytes).unwrap();
        let events = &reread.parts[0].measures[0].voices[0].events;

        let Event::Note(first) = &events[0] else {
            panic!()
        };
        assert_eq!(first.dynamic, Some(Dynamic::Mf));
        assert_eq!(first.wedge, Some(Wedge::CrescendoStart));
        let Event::Note(last) = &events[3] else {
            panic!()
        };
        assert_eq!(last.wedge, Some(Wedge::Stop));
    }

    #[test]
    fn articulations_ornaments_and_fermata_round_trip() {
        let mut score = scale_score();
        let Event::Note(note) = &mut score.parts[0].measures[0].voices[0].events[0] else {
            panic!()
        };
        note.articulations.push(Articulation::Accent);
        note.articulations.push(Articulation::Staccato);
        note.ornaments.push(Ornament::TrillMark);
        note.fermata = true;

        let bytes = MusicXmlFormat.write(&score).unwrap();
        let reread = MusicXmlFormat.read(&bytes).unwrap();
        let Event::Note(reread_note) = &reread.parts[0].measures[0].voices[0].events[0] else {
            panic!()
        };

        assert!(reread_note.articulations.contains(&Articulation::Accent));
        assert!(reread_note.articulations.contains(&Articulation::Staccato));
        assert!(reread_note.ornaments.contains(&Ornament::TrillMark));
        assert!(reread_note.fermata);
    }

    #[test]
    fn transposition_round_trips() {
        let mut score = scale_score();
        for transposition in [
            Transposition {
                diatonic: -1,
                chromatic: -2,
            },
            // Tenor saxophone: a major ninth down, written with an
            // octave-change.
            Transposition {
                diatonic: -8,
                chromatic: -14,
            },
        ] {
            score.parts[0].instrument.transposition = transposition;
            let reread = round_trip(&score);
            assert_eq!(reread.parts[0].instrument.transposition, transposition);
            assert_eq!(
                reread.parts[0].measures[0].attributes.key_signature,
                score.parts[0].measures[0].attributes.key_signature
            );
        }
        let text = String::from_utf8(MusicXmlFormat.write(&score).unwrap()).unwrap();
        assert!(text.contains("<octave-change>-1</octave-change>"));
    }

    #[test]
    fn transposition_without_diatonic_gets_nearest_interval() {
        let score = read_measures(
            r#"<measure number="1">
              <attributes><divisions>1</divisions>
                <transpose><chromatic>-9</chromatic></transpose>
              </attributes>
              <note><pitch><step>C</step><octave>4</octave></pitch><duration>4</duration><type>whole</type></note>
            </measure>"#,
        );
        assert_eq!(
            score.parts[0].instrument.transposition,
            Transposition {
                diatonic: -5,
                chromatic: -9,
            }
        );
    }

    #[test]
    fn tempo_round_trips() {
        let mut score = scale_score();
        score.parts[0].measures[0].attributes.tempo = Some(Tempo { bpm: 96.0 });

        let bytes = MusicXmlFormat.write(&score).unwrap();
        let reread = MusicXmlFormat.read(&bytes).unwrap();

        assert_eq!(
            reread.parts[0].measures[0].attributes.tempo,
            Some(Tempo { bpm: 96.0 })
        );
    }

    #[test]
    fn repeats_endings_and_navigation_round_trip() {
        let mut score = scale_score();
        score.parts[0].measures[0].barline.repeat_start = true;
        score.parts[0].measures.push(Measure::single_voice(
            2,
            MeasureAttributes::default(),
            vec![Event::Rest(Rest::new(Duration::new(NoteValue::Whole)))],
        ));
        score.parts[0].measures[1].barline.repeat_end = Some(2);
        score.parts[0].measures[1].barline.ending = Some(Ending {
            numbers: vec![1],
            measures: 1,
            closed: true,
        });
        score.parts[0].measures[1].navigation = vec![Navigation::DalSegnoAlFine];

        let bytes = MusicXmlFormat.write(&score).unwrap();
        let reread = MusicXmlFormat.read(&bytes).unwrap();
        let measures = &reread.parts[0].measures;

        assert!(measures[0].barline.repeat_start);
        assert_eq!(measures[1].barline.repeat_end, Some(2));
        assert_eq!(
            measures[1].barline.ending,
            Some(Ending {
                numbers: vec![1],
                measures: 1,
                closed: true,
            })
        );
        assert_eq!(measures[1].navigation, vec![Navigation::DalSegnoAlFine]);
        let _: &Barline = &measures[0].barline;
    }

    fn quarter(step: Step) -> Note {
        Note::new(
            Pitch::new(step, 0, 4),
            Duration::new(NoteValue::Quarter),
            Tie::None,
        )
    }

    fn round_trip(score: &Score) -> Score {
        let bytes = MusicXmlFormat.write(score).unwrap();
        MusicXmlFormat.read(&bytes).unwrap()
    }

    /// Wraps the given `<measure>` elements into a minimal one-part document
    /// (4/4, one division per quarter note).
    fn read_measures(measures: &str) -> Score {
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="4.0">
  <part-list><score-part id="P1"><part-name>Music</part-name></score-part></part-list>
  <part id="P1">{measures}</part>
</score-partwise>"#
        );
        MusicXmlFormat.read(xml.as_bytes()).unwrap()
    }

    const ATTRIBUTES: &str = "<attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>";

    fn xml_quarter(step: &str) -> String {
        format!(
            "<note><pitch><step>{step}</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><type>quarter</type></note>"
        )
    }

    fn all_chord_kinds() -> Vec<ChordKind> {
        vec![
            ChordKind::Major,
            ChordKind::Minor,
            ChordKind::Augmented,
            ChordKind::Diminished,
            ChordKind::Dominant,
            ChordKind::MajorSeventh,
            ChordKind::MinorSeventh,
            ChordKind::DiminishedSeventh,
            ChordKind::AugmentedSeventh,
            ChordKind::HalfDiminished,
            ChordKind::MajorMinor,
            ChordKind::MajorSixth,
            ChordKind::MinorSixth,
            ChordKind::DominantNinth,
            ChordKind::MajorNinth,
            ChordKind::MinorNinth,
            ChordKind::Dominant11th,
            ChordKind::Major11th,
            ChordKind::Minor11th,
            ChordKind::Dominant13th,
            ChordKind::Major13th,
            ChordKind::Minor13th,
            ChordKind::SuspendedSecond,
            ChordKind::SuspendedFourth,
            ChordKind::Power,
            ChordKind::Other("7b9".to_string()),
        ]
    }

    #[test]
    fn every_chord_kind_round_trips() {
        let mut score = scale_score();
        let measure = score.parts[0].measures[0].clone();
        score.parts[0].measures = all_chord_kinds()
            .into_iter()
            .enumerate()
            .map(|(i, kind)| {
                let mut m = measure.clone();
                m.number = i as u32 + 1;
                if i > 0 {
                    m.attributes = MeasureAttributes::default();
                }
                m.voices[0].events[0].set_chord_symbol(Some(ChordSymbol {
                    root: ChordRoot::new(Step::B, -1),
                    kind,
                    bass: Some(ChordRoot::new(Step::F, 1)),
                }));
                m.voices[0].events[2].set_chord_symbol(Some(ChordSymbol::new(
                    ChordRoot::new(Step::G, 0),
                    ChordKind::Major,
                )));
                m
            })
            .collect();

        assert_eq!(round_trip(&score), score);
    }

    #[test]
    fn chord_symbols_on_rests_chords_and_no_chord_round_trip() {
        let mut score = scale_score();
        let mut rest = Rest::new(Duration::new(NoteValue::Quarter));
        rest.chord_symbol = Some(ChordSymbol::no_chord());
        let mut chord = Event::Chord(vec![quarter(Step::C), quarter(Step::E)]);
        chord.set_chord_symbol(ChordSymbol::parse("Am7/C"));
        let events = &mut score.parts[0].measures[0].voices[0].events;
        events[0] = Event::Rest(rest);
        events[1] = chord;

        let reread = round_trip(&score);
        assert_eq!(reread, score);
        let events = &reread.parts[0].measures[0].voices[0].events;
        assert_eq!(events[1].chord_symbol().unwrap().to_string(), "Am7/C");
    }

    #[test]
    fn reads_harmony_elements() {
        let measure = format!(
            r#"<measure number="1">{ATTRIBUTES}
  <harmony><root><root-step>G</root-step></root><kind>dominant</kind>
    <degree><degree-value>9</degree-value><degree-alter>-1</degree-alter><degree-type>add</degree-type></degree></harmony>
  {n1}
  <harmony><root><root-step>E</root-step><root-alter>-1</root-alter></root><kind text="+">augmented</kind>
    <bass><bass-step>G</bass-step></bass></harmony>
  {n2}
  <harmony><kind>none</kind></harmony>
  {n3}
  <harmony><root><root-step>D</root-step></root><kind text="7alt">other</kind></harmony>
  <note><rest/><duration>1</duration><voice>1</voice><type>quarter</type></note>
</measure>"#,
            n1 = xml_quarter("C"),
            n2 = xml_quarter("D"),
            n3 = xml_quarter("E"),
        );
        let score = read_measures(&measure);
        let symbols: Vec<String> = score.parts[0].measures[0].voices[0]
            .events
            .iter()
            .map(|e| e.chord_symbol().unwrap().to_string())
            .collect();
        assert_eq!(symbols, ["G7b9", "Ebaug/G", "N.C.", "D7alt"]);
        let first = score.parts[0].measures[0].voices[0].events[0].chord_symbol();
        assert_eq!(first.unwrap().kind, ChordKind::Other("7b9".to_string()));
    }

    #[test]
    fn harmony_attaches_to_the_following_voice_after_backup() {
        let measure = format!(
            r#"<measure number="1">{ATTRIBUTES}
  <note><pitch><step>C</step><octave>5</octave></pitch><duration>4</duration><voice>1</voice><type>whole</type></note>
  <backup><duration>4</duration></backup>
  <harmony><root><root-step>F</root-step></root><kind>major</kind></harmony>
  <note><pitch><step>F</step><octave>3</octave></pitch><duration>4</duration><voice>2</voice><type>whole</type></note>
</measure>"#
        );
        let score = read_measures(&measure);
        let voices = &score.parts[0].measures[0].voices;
        assert_eq!(voices[0].events[0].chord_symbol(), None);
        assert_eq!(voices[1].events[0].chord_symbol().unwrap().to_string(), "F");
    }

    #[test]
    fn rest_fermata_and_remaining_marks_round_trip() {
        let mut score = scale_score();
        let mut rest = Rest::new(Duration::new(NoteValue::Quarter));
        rest.fermata = true;
        let mut note = quarter(Step::G);
        note.articulations = vec![Articulation::BreathMark, Articulation::Caesura];
        note.ornaments = vec![Ornament::WavyLine, Ornament::Tremolo(3), Ornament::Mordent];
        let mut grace = Note::new(
            Pitch::new(Step::A, -1, 4),
            Duration::dotted(NoteValue::Sixteenth, 1),
            Tie::None,
        );
        grace.grace = true;
        grace.articulations = vec![Articulation::Accent];
        let events = &mut score.parts[0].measures[0].voices[0].events;
        events[0] = Event::Rest(rest);
        events[1] = Event::Note(note);
        events.insert(2, Event::Note(grace));

        assert_eq!(round_trip(&score), score);
    }

    #[test]
    fn every_dynamic_and_wedge_round_trips() {
        let dynamics = [
            Dynamic::P,
            Dynamic::Pp,
            Dynamic::Ppp,
            Dynamic::Pppp,
            Dynamic::Ppppp,
            Dynamic::Pppppp,
            Dynamic::F,
            Dynamic::Ff,
            Dynamic::Fff,
            Dynamic::Ffff,
            Dynamic::Fffff,
            Dynamic::Ffffff,
            Dynamic::Mp,
            Dynamic::Mf,
            Dynamic::Sf,
            Dynamic::Sfp,
            Dynamic::Sfpp,
            Dynamic::Fp,
            Dynamic::Rf,
            Dynamic::Rfz,
            Dynamic::Sfz,
            Dynamic::Sffz,
            Dynamic::Fz,
            Dynamic::N,
            Dynamic::Pf,
            Dynamic::Sfzp,
            Dynamic::Other("sfffz".to_string()),
        ];
        let wedges = [Wedge::CrescendoStart, Wedge::Stop, Wedge::DiminuendoStart];
        let mut score = scale_score();
        score.parts[0].measures[0].voices[0].events = dynamics
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let mut n = quarter(Step::C);
                n.dynamic = Some(d.clone());
                n.wedge = Some(wedges[i % 3]);
                Event::Note(n)
            })
            .collect();

        assert_eq!(round_trip(&score), score);
    }

    #[test]
    fn reads_notation_dynamics_and_trailing_wedge_stop() {
        let measure = format!(
            r#"<measure number="1">{ATTRIBUTES}
  <direction><direction-type><wedge type="diminuendo"/></direction-type></direction>
  <note><pitch><step>C</step><octave>4</octave></pitch><duration>2</duration><voice>1</voice><type>half</type>
    <notations><dynamics><sfz/></dynamics></notations></note>
  {n}{n}
  <direction><direction-type><wedge type="stop"/></direction-type></direction>
</measure>"#,
            n = xml_quarter("D"),
        );
        let score = read_measures(&measure);
        let events = &score.parts[0].measures[0].voices[0].events;
        let (Event::Note(first), Event::Note(last)) = (&events[0], &events[2]) else {
            panic!()
        };
        assert_eq!(first.dynamic, Some(Dynamic::Sfz));
        assert_eq!(first.wedge, Some(Wedge::DiminuendoStart));
        assert_eq!(last.wedge, Some(Wedge::Stop));
    }

    #[test]
    fn reads_grace_note_type_and_rest_fermata() {
        let measure = format!(
            r#"<measure number="1">{ATTRIBUTES}
  <note><grace slash="yes"/><pitch><step>B</step><octave>4</octave></pitch><voice>1</voice><type>16th</type></note>
  <note><pitch><step>C</step><octave>5</octave></pitch><duration>3</duration><voice>1</voice><type>half</type><dot/></note>
  <note><rest/><duration>1</duration><voice>1</voice><type>quarter</type><notations><fermata/></notations></note>
</measure>"#
        );
        let score = read_measures(&measure);
        let events = &score.parts[0].measures[0].voices[0].events;
        assert_eq!(events.len(), 3);
        let Event::Note(grace) = &events[0] else {
            panic!()
        };
        assert!(grace.grace);
        assert_eq!(grace.duration, Duration::new(NoteValue::Sixteenth));
        let Event::Rest(rest) = &events[2] else {
            panic!()
        };
        assert!(rest.fermata);
    }

    #[test]
    fn every_barline_style_round_trips() {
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
        let mut score = scale_score();
        let measure = score.parts[0].measures[0].clone();
        score.parts[0].measures = kinds
            .iter()
            .enumerate()
            .map(|(i, &kind)| {
                let mut m = measure.clone();
                m.number = i as u32 + 1;
                if i > 0 {
                    m.attributes = MeasureAttributes::default();
                }
                m.barline.kind = kind;
                m.barline.repeat_start = i == 2;
                m
            })
            .collect();

        assert_eq!(round_trip(&score), score);
    }

    #[test]
    fn left_barline_style_does_not_set_measure_barline() {
        let measure = format!(
            r#"<measure number="1">
  <barline location="left"><bar-style>heavy-light</bar-style><repeat direction="forward"/></barline>
  {ATTRIBUTES}
  <note><rest/><duration>4</duration><voice>1</voice><type>whole</type></note>
  <barline location="right"><bar-style>light-heavy</bar-style><repeat direction="backward"/></barline>
</measure>"#
        );
        let score = read_measures(&measure);
        let barline = &score.parts[0].measures[0].barline;
        assert!(barline.repeat_start);
        assert_eq!(barline.repeat_end, Some(2));
        assert_eq!(barline.kind, BarlineType::LightHeavy);
    }

    #[test]
    fn volta_brackets_round_trip_and_are_closed() {
        let mut score = scale_score();
        let measure = score.parts[0].measures[0].clone();
        score.parts[0].measures = (1..=5)
            .map(|n| {
                let mut m = measure.clone();
                m.number = n;
                if n > 1 {
                    m.attributes = MeasureAttributes::default();
                }
                m
            })
            .collect();
        let measures = &mut score.parts[0].measures;
        measures[0].barline.repeat_start = true;
        // A closed two-measure 1st ending, then an open two-measure 2nd
        // ending.
        measures[1].barline.ending = Some(Ending {
            numbers: vec![1, 2],
            measures: 2,
            closed: true,
        });
        measures[2].barline.repeat_end = Some(3);
        measures[3].barline.ending = Some(Ending {
            numbers: vec![3],
            measures: 2,
            closed: false,
        });
        measures[4].barline.kind = BarlineType::LightHeavy;

        let bytes = MusicXmlFormat.write(&score).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(text.contains(r#"<ending number="1,2" type="start">1, 2.</ending>"#));
        assert!(text.contains(r#"<ending number="1,2" type="stop"/>"#));
        assert!(text.contains(r#"<ending number="3" type="start">3.</ending>"#));
        assert!(text.contains(r#"<ending number="3" type="discontinue"/>"#));
        assert_eq!(MusicXmlFormat.read(&bytes).unwrap(), score);
    }

    #[test]
    fn one_measure_closed_and_open_endings_round_trip() {
        let mut score = scale_score();
        let measure = score.parts[0].measures[0].clone();
        score.parts[0].measures = (1..=3)
            .map(|n| {
                let mut m = measure.clone();
                m.number = n;
                if n > 1 {
                    m.attributes = MeasureAttributes::default();
                }
                m
            })
            .collect();
        let measures = &mut score.parts[0].measures;
        // A closed one-measure 1st ending without a repeat (not inferable
        // from the repeat any more), then an open one-measure 2nd ending.
        measures[1].barline.ending = Some(Ending {
            numbers: vec![1],
            measures: 1,
            closed: true,
        });
        measures[2].barline.ending = Some(Ending {
            numbers: vec![2],
            measures: 1,
            closed: false,
        });

        let bytes = MusicXmlFormat.write(&score).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(text.contains(r#"<ending number="1" type="stop"/>"#));
        assert!(text.contains(r#"<ending number="2" type="discontinue"/>"#));
        assert_eq!(MusicXmlFormat.read(&bytes).unwrap(), score);
    }

    #[test]
    fn several_navigation_marks_in_one_measure_round_trip() {
        let mut score = scale_score();
        score.parts[0].measures[0].navigation = vec![Navigation::Segno, Navigation::ToCoda];
        let bytes = MusicXmlFormat.write(&score).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        // The segno opens the measure, the To Coda closes it.
        let segno = text.find("<segno").unwrap();
        let to_coda = text.find("<words>To Coda</words>").unwrap();
        let first_note = text.find("<note").unwrap();
        assert!(segno < first_note && first_note < to_coda);
        assert_eq!(MusicXmlFormat.read(&bytes).unwrap(), score);
    }

    #[test]
    fn every_navigation_mark_round_trips_with_visible_text() {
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
        let mut score = scale_score();
        let measure = score.parts[0].measures[0].clone();
        score.parts[0].measures = marks
            .iter()
            .enumerate()
            .map(|(i, &mark)| {
                let mut m = measure.clone();
                m.number = i as u32 + 1;
                if i > 0 {
                    m.attributes = MeasureAttributes::default();
                }
                m.navigation = vec![mark];
                m
            })
            .collect();

        let bytes = MusicXmlFormat.write(&score).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(text.contains("<segno"));
        assert!(text.contains("<coda"));
        assert!(text.contains("<words>D.S. al Coda</words>"));
        assert_eq!(MusicXmlFormat.read(&bytes).unwrap(), score);
    }

    #[test]
    fn reads_navigation_from_words_without_sound() {
        let words = |text: &str| {
            format!(
                r#"<direction placement="above"><direction-type><words>{text}</words></direction-type></direction>"#
            )
        };
        let rest = "<note><rest/><duration>4</duration><voice>1</voice><type>whole</type></note>";
        let measures = format!(
            r#"<measure number="1">{ATTRIBUTES}{rest}{}</measure>
<measure number="2">{rest}{}</measure>
<measure number="3">{rest}{}</measure>
<measure number="4">{}{rest}</measure>"#,
            words("D.C. al Fine"),
            words("Fine"),
            words("To Coda"),
            words("dal  segno"),
        );
        let score = read_measures(&measures);
        let marks: Vec<_> = score.parts[0]
            .measures
            .iter()
            .map(|m| m.navigation.clone())
            .collect();
        assert_eq!(
            marks,
            [
                vec![Navigation::DaCapoAlFine],
                vec![Navigation::Fine],
                vec![Navigation::ToCoda],
                vec![Navigation::DalSegno]
            ]
        );
    }

    #[test]
    fn octave_clefs_round_trip() {
        for clef in [
            Clef::TrebleOctaveDown,
            Clef::TrebleOctaveUp,
            Clef::BassOctaveDown,
            Clef::BassOctaveUp,
        ] {
            let mut score = scale_score();
            score.parts[0].measures[0].attributes.clef = Some(clef);
            let bytes = MusicXmlFormat.write(&score).unwrap();
            let reread = MusicXmlFormat.read(&bytes).unwrap();
            assert_eq!(reread.parts[0].measures[0].attributes.clef, Some(clef));
        }
    }

    fn read_reporting(xml: &str) -> (Score, LossReport) {
        let mut losses = LossReport::new();
        let score = MusicXmlFormat
            .read_reporting(xml.as_bytes(), &mut losses)
            .unwrap();
        (score, losses)
    }

    fn document(part_list: &str, measures: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="4.0">
  {part_list}
  <part id="P1">{measures}</part>
</score-partwise>"#
        )
    }

    const PART_LIST: &str =
        r#"<part-list><score-part id="P1"><part-name>Music</part-name></score-part></part-list>"#;

    #[test]
    fn simple_score_loses_nothing() {
        let mut losses = LossReport::new();
        let bytes = MusicXmlFormat
            .write_reporting(&scale_score(), &mut losses)
            .unwrap();
        assert!(losses.is_empty(), "{losses}");
        MusicXmlFormat.read_reporting(&bytes, &mut losses).unwrap();
        assert!(losses.is_empty(), "{losses}");

        let notes: String = ["C", "D", "E", "F"].map(xml_quarter).concat();
        let measure = format!(
            r#"<measure number="1">{ATTRIBUTES}<direction><direction-type><dynamics><mf/></dynamics></direction-type><sound tempo="96"/></direction>{notes}</measure>"#
        );
        let (_, losses) = read_reporting(&document(PART_LIST, &measure));
        assert!(losses.is_empty(), "{losses}");
    }

    #[test]
    fn reports_what_reading_drops() {
        let part_list = r#"<identification>
    <creator type="composer">Anon.</creator>
    <creator type="lyricist">Someone</creator>
    <rights>Public domain</rights>
  </identification>
  <part-list><score-part id="P1"><part-name>Voice</part-name>
    <midi-instrument id="P1-I1"><midi-program>53</midi-program></midi-instrument>
  </score-part></part-list>"#;
        let measure = r#"<measure number="1">
  <attributes><divisions>4</divisions><key><fifths>0</fifths><mode>dorian</mode></key>
    <time><beats>4</beats><beat-type>4</beat-type></time><staves>2</staves>
    <clef number="1"><sign>C</sign><line>1</line></clef></attributes>
  <direction><direction-type><rehearsal>A</rehearsal></direction-type></direction>
  <direction><direction-type><words>dolce</words></direction-type></direction>
  <note><pitch><step>C</step><octave>4</octave></pitch><duration>2</duration><voice>1</voice><type>eighth</type>
    <notations><slur type="start"/><technical><fingering>1</fingering></technical></notations>
    <lyric><text>la</text></lyric></note>
  <note><pitch><step>D</step><octave>4</octave></pitch><duration>2</duration><voice>1</voice><type>eighth</type>
    <notations><slur type="stop"/></notations><lyric><text>la</text></lyric></note>
  <note><unpitched><display-step>E</display-step><display-octave>4</display-octave></unpitched><duration>4</duration><voice>1</voice><type>quarter</type></note>
  <note><pitch><step>E</step><octave>4</octave></pitch><duration>8</duration><voice>1</voice><type>128th</type></note>
</measure>"#;
        let (score, losses) = read_reporting(&document(part_list, measure));
        assert_eq!(score.composer.as_deref(), Some("Anon."));
        assert_eq!(score.credits.lyricist.as_deref(), Some("Someone"));
        assert_eq!(score.credits.copyright.as_deref(), Some("Public domain"));
        assert_eq!(score.parts[0].instrument.midi_program, Some(52));
        // Church modes, soprano clefs and 128ths are the model's own now.
        let first = &score.parts[0].measures[0];
        assert_eq!(
            first.attributes.key_signature.map(|k| k.mode),
            Some(Mode::Dorian)
        );
        assert_eq!(first.attributes.clef, Some(Clef::Soprano));
        assert_eq!(score.parts[0].staves, 2);
        assert_eq!(first.rehearsal_mark.as_deref(), Some("A"));
        assert_eq!(first.directions[0].text, "dolce");
        let Event::Note(c) = &first.voices[0].events[0] else {
            panic!("expected a note");
        };
        assert_eq!(c.slur, scores_core::Slur::Start);
        assert_eq!(c.technical, vec![scores_core::Technical::Fingering(1)]);
        assert_eq!(c.lyrics[0].text, "la");
        // Only the unpitched note is lost.
        assert_eq!(
            losses.get("unpitched percussion notes, read as rests"),
            1,
            "{losses}"
        );
        assert_eq!(losses.iter().count(), 1, "{losses}");
        let Some(Event::Note(last)) = first.voices[0].events.last() else {
            panic!("expected a note");
        };
        assert_eq!(last.duration.base, NoteValue::OneHundredTwentyEighth);
    }

    #[test]
    fn navigation_words_and_sounded_metronome_are_not_losses() {
        let measure = format!(
            r#"<measure number="1">{ATTRIBUTES}
  <direction><direction-type><metronome><beat-unit>quarter</beat-unit><per-minute>80</per-minute></metronome></direction-type><sound tempo="80"/></direction>
  {}
  <direction><direction-type><words>D.S. al Fine</words></direction-type></direction>
</measure>"#,
            xml_quarter("C")
        );
        let (_, losses) = read_reporting(&document(PART_LIST, &measure));
        assert!(losses.is_empty(), "{losses}");
    }

    #[test]
    fn reports_what_writing_drops() {
        let mut score = scale_score();
        score.parts[0].instrument.midi_program = Some(0);
        let events = &mut score.parts[0].measures[0].voices[0].events;
        if let Event::Note(note) = &mut events[0] {
            note.slur = scores_core::Slur::Start;
            note.notehead = scores_core::Notehead::Cross;
        }
        if let Event::Note(note) = &mut events[1] {
            note.slur = scores_core::Slur::Stop;
        }
        let mut upper = quarter(Step::E);
        upper.dynamic = Some(Dynamic::F);
        events[2] = Event::Chord(vec![quarter(Step::C), upper]);

        let mut losses = LossReport::new();
        MusicXmlFormat.write_reporting(&score, &mut losses).unwrap();
        // MIDI programs, slurs and noteheads are written; only a chord's
        // first note carries its dynamic.
        assert_eq!(losses.get("dynamics"), 1, "{losses}");
        assert_eq!(losses.iter().count(), 1, "{losses}");
    }

    #[test]
    fn grand_staff_round_trips() {
        let mut right: Vec<Event> = [Step::C, Step::D, Step::E, Step::F]
            .into_iter()
            .map(|step| Event::Note(quarter(step)))
            .collect();
        if let Event::Note(note) = &mut right[2] {
            note.pitch.octave = 3;
            note.staff = Some(1);
        }
        let left = vec![Event::Note(Note::new(
            Pitch::new(Step::C, 0, 3),
            Duration::new(NoteValue::Whole),
            Tie::None,
        ))];
        let mut attributes = MeasureAttributes {
            time_signature: Some(TimeSignature::new(4, 4)),
            clef: Some(Clef::Treble),
            ..MeasureAttributes::default()
        };
        attributes.set_clef(1, Some(Clef::Bass));
        let mut measure = Measure::single_voice(1, attributes, right);
        measure.voices.push(Voice {
            number: 5,
            staff: 1,
            events: left,
        });
        let original = Score {
            parts: vec![Part {
                id: "P1".into(),
                staves: 2,
                measures: vec![measure],
                ..Part::default()
            }],
            ..Score::default()
        };
        let mut losses = LossReport::new();
        let bytes = MusicXmlFormat
            .write_reporting(&original, &mut losses)
            .unwrap();
        assert!(losses.is_empty(), "{losses}");
        let reread = MusicXmlFormat.read(&bytes).unwrap();
        let part = &reread.parts[0];
        assert_eq!(part.staves, 2);
        let measure = &part.measures[0];
        assert_eq!(measure.attributes.clef_of(0), Some(Clef::Treble));
        assert_eq!(measure.attributes.clef_of(1), Some(Clef::Bass));
        assert_eq!(measure.voices, original.parts[0].measures[0].voices);
    }

    #[test]
    fn beams_and_stems_round_trip() {
        let eighth = |step, beam| {
            let mut n = Note::new(
                Pitch::new(step, 0, 4),
                Duration::new(NoteValue::Eighth),
                Tie::None,
            );
            n.beam = beam;
            n.stem = Some(scores_core::Stem::Down);
            Event::Note(n)
        };
        use scores_core::Beam::{Begin, Continue, End};
        let mut score = scale_score();
        let events = vec![
            eighth(Step::C, Some(Begin)),
            eighth(Step::D, Some(Continue)),
            eighth(Step::E, Some(End)),
            eighth(Step::F, None),
            Event::Rest(Rest::new(Duration::new(NoteValue::Half))),
        ];
        score.parts[0].measures[0].voices[0].events = events.clone();
        let reread = round_trip(&score);
        assert_eq!(reread.parts[0].measures[0].voices[0].events, events);
    }

    #[test]
    fn round_trips_every_model_feature_musicxml_has() {
        use scores_core::{
            Arpeggio, CompositeMeter, Credits, Direction, LineStyle, Lyric, Notehead, Placement,
            Slur, Spanner, SpannerKind, Syllabic, TabPosition, Technical, TimeSymbol,
        };
        let q = |step, octave| {
            Note::new(
                Pitch::new(step, 0, octave),
                Duration::new(NoteValue::Quarter),
                Tie::None,
            )
        };
        // Measure 1 (4/4, C): lyrics, a dotted slur, a fingering, a cross
        // notehead, an 8va over two notes and a pedal with a change.
        let mut a = q(Step::C, 5);
        a.lyrics = vec![Lyric {
            verse: 1,
            text: "Hal".into(),
            syllabic: Syllabic::Begin,
            extend: false,
            label: None,
        }];
        a.slur = Slur::Start;
        a.slur_style = LineStyle::Dotted;
        a.technical = vec![Technical::Fingering(3), Technical::UpBow];
        a.spanners = vec![
            Spanner::start(SpannerKind::Ottava(1)),
            Spanner::start(SpannerKind::Pedal { line: true }),
        ];
        let mut b = q(Step::D, 5);
        b.lyrics = vec![Lyric {
            verse: 1,
            text: "lo".into(),
            syllabic: Syllabic::End,
            extend: true,
            label: None,
        }];
        b.slur = Slur::Stop;
        b.notehead = Notehead::Cross;
        // A pedal change (written before the note) reads before the
        // ottava's end (written after it); the order means nothing.
        b.spanners = vec![
            Spanner::stop(SpannerKind::Pedal { line: true }),
            Spanner::start(SpannerKind::Pedal { line: true }),
            Spanner::stop(SpannerKind::Ottava(1)),
        ];
        let mut c = q(Step::E, 4);
        c.spanners = vec![
            Spanner::start(SpannerKind::Glissando { wavy: true }),
            Spanner::start(SpannerKind::Line {
                style: LineStyle::Dashed,
                text: Some("cresc.".into()),
            }),
        ];
        let mut d = q(Step::G, 4);
        d.spanners = vec![
            Spanner::stop(SpannerKind::Glissando { wavy: true }),
            Spanner::stop(SpannerKind::Pedal { line: true }),
            Spanner::stop(SpannerKind::Line {
                style: LineStyle::Dashed,
                text: None,
            }),
        ];
        let mut first = Measure::single_voice(
            1,
            MeasureAttributes {
                time_signature: Some(TimeSignature {
                    symbol: TimeSymbol::Common,
                    ..TimeSignature::new(4, 4)
                }),
                clef: Some(Clef::Treble),
                ..MeasureAttributes::default()
            },
            vec![
                Event::Note(a),
                Event::Note(b),
                Event::Note(c),
                Event::Note(d),
            ],
        );
        first.rehearsal_mark = Some("A".into());
        first.directions.push(Direction {
            position: 2.0,
            text: "dolce".into(),
            placement: Placement::Below,
            staff: 0,
        });
        first.clef_changes.push(scores_core::ClefChange {
            position: 3.0,
            clef: Clef::Bass,
            staff: 0,
        });

        // Measure 2 (3+2/8): a rolled chord with tab positions, a slashed
        // grace note, a cue note and a two-note tremolo.
        let mut chord = vec![q(Step::C, 4), q(Step::E, 4)];
        chord[0].duration = Duration::new(NoteValue::Eighth);
        chord[1].duration = Duration::new(NoteValue::Eighth);
        chord[0].arpeggio = Some(Arpeggio::Up);
        chord[0].tab = Some(TabPosition { string: 5, fret: 3 });
        chord[1].tab = Some(TabPosition { string: 4, fret: 2 });
        let mut grace = q(Step::D, 4);
        grace.grace = true;
        grace.grace_slash = true;
        grace.duration = Duration::new(NoteValue::Eighth);
        let mut cue = q(Step::F, 4);
        cue.cue = true;
        cue.duration = Duration::new(NoteValue::Eighth);
        let mut t1 = q(Step::C, 4);
        t1.duration = Duration::new(NoteValue::Eighth);
        t1.ornaments = vec![scores_core::Ornament::TremoloPair(2)];
        let mut t2 = q(Step::G, 4);
        t2.duration = Duration::new(NoteValue::Eighth);
        let mut cue_rest = Rest::new(Duration::new(NoteValue::Eighth));
        cue_rest.cue = true;
        let second = Measure::single_voice(
            2,
            MeasureAttributes {
                time_signature: Some(TimeSignature {
                    composite: CompositeMeter::new(&[(3, 8), (2, 8)]),
                    ..TimeSignature::new(5, 8)
                }),
                ..MeasureAttributes::default()
            },
            vec![
                Event::Chord(chord),
                Event::Note(grace),
                Event::Note(cue),
                Event::Note(t1),
                Event::Note(t2),
                Event::Rest(cue_rest),
            ],
        );

        let original = Score {
            title: Some("Song".into()),
            composer: Some("Composer".into()),
            credits: Credits {
                subtitle: Some("for voice".into()),
                lyricist: Some("Poet".into()),
                arranger: Some("Arranger".into()),
                copyright: Some("© 2026".into()),
            },
            parts: vec![Part {
                id: "P1".into(),
                name: Some("Guitar".into()),
                short_name: Some("Gtr.".into()),
                measures: vec![first, second],
                instrument: scores_core::Instrument {
                    midi_program: Some(24),
                    ..Default::default()
                },
                tuning: [
                    (Step::E, 4),
                    (Step::B, 3),
                    (Step::G, 3),
                    (Step::D, 3),
                    (Step::A, 2),
                    (Step::E, 2),
                ]
                .into_iter()
                .map(|(step, octave)| Pitch::new(step, 0, octave))
                .collect(),
                capo: 2,
                ..Part::default()
            }],
            ..Score::default()
        };
        let mut losses = LossReport::new();
        let bytes = MusicXmlFormat
            .write_reporting(&original, &mut losses)
            .unwrap();
        assert!(losses.is_empty(), "{losses}");
        let mut losses = LossReport::new();
        let back = MusicXmlFormat.read_reporting(&bytes, &mut losses).unwrap();
        assert!(losses.is_empty(), "{losses}");
        assert_eq!(back.credits, original.credits);
        let (part, expected) = (&back.parts[0], &original.parts[0]);
        assert_eq!(part.short_name, expected.short_name);
        assert_eq!(part.instrument, expected.instrument);
        assert_eq!(part.tuning, expected.tuning);
        assert_eq!(part.capo, 2);
        for (m, (read, written)) in part.measures.iter().zip(&expected.measures).enumerate() {
            assert_eq!(read.voices, written.voices, "measure {}", m + 1);
            assert_eq!(read.directions, written.directions, "measure {}", m + 1);
            assert_eq!(read.clef_changes, written.clef_changes, "measure {}", m + 1);
            assert_eq!(
                read.rehearsal_mark,
                written.rehearsal_mark,
                "measure {}",
                m + 1
            );
            assert_eq!(
                read.attributes.time_signature,
                written.attributes.time_signature,
                "measure {}",
                m + 1
            );
        }
    }
}
