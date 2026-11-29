//! Guitar Pro plugin, on top of the [`guitarpro`] crate's binary GP3/GP4/GP5
//! reader/writer (its `model::legacy` object model). GP6 (`.gpx`) and GP7+
//! (`.gp`) files, a different, zip/XML-based format, are read too (the
//! crate imports them into the same object model; the kind of file is
//! told from its content), adding track short names and named ornaments
//! (upper/lower mordent, turn, inverted turn). Writing always produces GP5,
//! so only the GP3/4/5 extensions are claimed.
//!
//! Guitar Pro is fundamentally tablature: a note is a `(string, fret)` pair
//! played on a track's tuned strings, not a notated pitch. Mapping that onto
//! [`scores_core::Pitch`] is exact in one direction (string+fret+tuning ->
//! MIDI number, reimplementing the crate's own (private) `Note::real_value`)
//! and a *choice* in the other (which string/fret plays a given pitch).
//! Each note's string and fret are read into
//! [`Note::tab`](scores_core::Note::tab), and the track's tuning and capo
//! into [`Part::tuning`](scores_core::Part::tuning) and
//! [`Part::capo`](scores_core::Part::capo); all are written back. A note
//! without a string of its own (or one the track can't play it on) goes
//! on the highest string that can play it in frets 0-24, falling back to
//! the closest clamped fret if none can.
//! A transposing part is written at sounding pitch (notes, key signatures
//! and chord diagrams), since tablature has no written pitch; it reads back
//! as a concert-pitch part.
//!
//! Both of a measure's (up to 2) voices are read/written. Beyond pitches,
//! rhythm, ties, key/time signatures and repeats, these round trip:
//!
//! - **Dynamics**: Guitar Pro has no dynamic markings, only a per-note
//!   velocity in 8 steps (ppp..fff). Reading emits a [`scores_core::Dynamic`]
//!   wherever a voice's velocity changes (tied continuations ignored),
//!   starting from Guitar Pro's default f - so an explicit leading f is
//!   indistinguishable from none. Writing plays every note at the latest
//!   dynamic's level; momentary/compound markings (sf, sfz, fz, rf, fp,
//!   sfp, ...) become one louder note that then falls back (fp-style ones:
//!   to p/pp), so they read back as plain levels.
//! - **Articulations**: accent, strong (heavy) accent, staccato, and the
//!   slide in/out effects as scoop (from below), plop (from above), doit
//!   (out upwards) and falloff (out downwards).
//! - **Ornaments**: trill mark (written as a whole-step trill), tremolo
//!   picking as `Tremolo(1..=3)` (8th/16th/32nd speed), vibrato as a wavy
//!   line (a wavy line next to a trill mark is taken as the trill's own
//!   line and not written as vibrato).
//! - **Grace notes**: a Guitar Pro grace is an effect on its main note (same
//!   string, own fret), read as a separate grace event before it. Only
//!   16th/triplet-16th/32nd grace lengths exist (longer ones are written as
//!   16ths), one grace per main note (the last of several consecutive grace
//!   events wins), it must be playable on its main note's string, and
//!   graces before a rest or at the end of a measure are dropped.
//! - **Chord symbols**: a beat's chord diagram, as a name-only chord (no
//!   fingering diagram) whose name is our shared text form, with the
//!   root/type/extension/bass fields filled in as far as Guitar Pro's
//!   chord vocabulary reaches. Reading prefers the name and falls back to
//!   those structured fields.
//! - **Endings**: `repeat_alternative` (a bitmask on every measure under a
//!   bracket) <-> one [`Ending`](scores_core::Ending) per run of measures
//!   sharing a mask, spanning the run. Guitar Pro has no closed/open hook,
//!   so a bracket reads as closed exactly when its last measure has a
//!   repeat-end (and that flag is dropped on writing).
//! - **Barline style**: only `double_bar` exists, read as light-light and
//!   written for light-light/heavy-heavy; every other style is written
//!   as a regular barline.
//! - **Navigation** (GP5 only; GP3/4 have no such marks): segno, coda, fine,
//!   D.C./D.S. (al fine/al coda) and "Da Coda" as to-coda. GP5's
//!   "double coda"/"segno segno" variants read as their single
//!   counterparts, and each sign can appear only once per song (if
//!   several measures carry the same one, `guitarpro` keeps the one
//!   playback jumps to).
//! - **Tempo**: the song's tempo and the tempo changes on beats (of any
//!   track). The model changes tempo only at a measure's start, so a change
//!   after a measure's first beat is read as starting the next measure.
//!   Changes are written on the first track's first beat of their measure,
//!   at most 255 BPM (a byte in the format).
//! - **Instruments**: a track's General MIDI program is its channel's
//!   (none for a drum track). On writing, each part gets its own channel,
//!   never the drum channel (wrapping around after 15 parts), with its
//!   program, or Guitar Pro's default steel-string guitar if it has none.
//! - **Drum tracks** <-> parts in a percussion clef: a drum track's frets
//!   are General MIDI drum keys (on strings tuned to 0), read as pitches
//!   with those MIDI numbers and written back the same way, on the drum
//!   channel.
//! - **Slurs** <-> hammer-ons and pull-offs: Guitar Pro's flag leads from
//!   its note to the next one (grace notes skipped), so a run of them reads
//!   as one slur, and every note under a slur but its last is written with
//!   the flag. One leading into a rest has nothing to land on and is
//!   dropped; a chord's slur is on its first note.
//! - **Dead notes** <-> cross noteheads, grace notes included, except on
//!   drum tracks, where a cross is just a drum's notehead (and so isn't
//!   kept). A tied-into note is never dead, since it only sustains.
//! - **Credits**: subtitle, words (lyricist) and copyright. Artist, album,
//!   date, tab writer and transcriber have no place in the model.
//! - **Lyrics**: Guitar Pro has five lines, one per verse, each sung from
//!   a starting measure on, one syllable per beat with notes of one track's
//!   first voice (`Hel-lo` splits a word, `+` joins words on one beat,
//!   trailing `_` holds a syllable on, `[...]` is a comment). Writing takes
//!   the first part with lyrics; a beat passed over is written as `+` (or
//!   `_` while a syllable is held).
//! - **Rehearsal marks** <-> markers (every track's, like repeats).
//! - **Text directions** <-> beat texts, on the first voice's beat at their
//!   position (always above the staff).
//! - **Technical marks**: left-hand fingerings (0 thumb to 4 little
//!   finger), natural harmonics, and pick strokes as up-/down-bow marks.
//! - **Arpeggios** <-> strums: a downstroke rolls the chord upwards (from
//!   the lowest string), an upstroke downwards; a plain arpeggio is written
//!   as a downstroke. The strum's speed isn't kept.
//! - **Glissandos** <-> shift slides to the next note (legato slides, under
//!   a slur, as a glissando plus slur). A chord's glissando is every one of
//!   its notes' slide.
//! - **Ottavas** <-> beats' 8va/8vb/15ma/15mb marks (GP5 only), a run of
//!   beats under one mark being one ottava.
//!
//! Unsupported: fermatas and hairpins (the binary format has neither -
//! "fade in" is a playback volume swell, not a notated crescendo), the
//! other articulations/ornaments (tenuto, mordents, turns, ...), other
//! technical marks (string numbers, open/stopped marks), pedal marks and
//! other lines, clefs, short names, arrangers, and the guitar-specific
//! techniques with no equivalent in our model (bends, artificial/pinch/
//! tapped harmonics, `palm_mute`, `let_ring`, `ghost_note`, right-hand
//! fingerings, rasgueados, chord diagrams' frets), which are dropped.
//! Noteheads other than a dead note's cross aren't kept. Multi-staff parts
//! are written as one track per staff.
//! Repeats/endings/barlines/navigation are shared by all tracks in Guitar
//! Pro, so on writing the first part that has them wins.
//!
//! What a conversion drops or approximates is reported, per occurrence,
//! through `read_reporting` (techniques, credits, notices, triplet feel, ... in
//! the file) and `write_reporting` (marks, voices, tuplets, ... in the
//! score that Guitar Pro can't hold).

mod convert;
mod lyrics;
mod read;
mod write;

use scores_core::{Format, FormatReader, FormatWriter, LossReport, Result, Score};

pub struct GuitarProFormat;

impl FormatReader for GuitarProFormat {
    fn read_reporting(&self, data: &[u8], losses: &mut LossReport) -> Result<Score> {
        read::read(data, losses)
    }
}

impl FormatWriter for GuitarProFormat {
    fn write_reporting(&self, score: &Score, losses: &mut LossReport) -> Result<Vec<u8>> {
        write::write(score, losses)
    }
}

impl Format for GuitarProFormat {
    fn id(&self) -> &'static str {
        "guitarpro"
    }

    fn name(&self) -> &'static str {
        "Guitar Pro"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["gp5", "gp4", "gp3"]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use guitarpro::model::legacy::effects::HarmonicEffect;
    use scores_core::{
        Arpeggio, Credits, Direction, Lyric, Placement, SpanEdge, Spanner, SpannerKind, Syllabic,
        Technical,
    };
    use scores_core::{
        Articulation, Barline, BarlineType, ChordKind, ChordRoot, ChordSymbol, Clef, Duration,
        Dynamic, Ending, Event, KeySignature, Measure, MeasureAttributes, Mode, Navigation, Note,
        NoteValue, Notehead, Ornament, Part, Pitch, Rest, Score, Slur, Step, Tempo, Tie,
        TimeSignature, Tuplet,
    };

    fn quarter(step: Step, octave: i8) -> Note {
        Note::new(
            Pitch::new(step, 0, octave),
            Duration::new(NoteValue::Quarter),
            Tie::None,
        )
    }

    fn round_trip(score: &Score) -> Score {
        let bytes = GuitarProFormat.write(score).unwrap();
        GuitarProFormat.read(&bytes).unwrap()
    }

    fn first_voice(score: &Score, measure: usize) -> &[Event] {
        &score.parts[0].measures[measure].voices[0].events
    }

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
                name: Some("Guitar".to_string()),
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
    fn writes_a_parseable_gp5_file() {
        let bytes = GuitarProFormat.write(&scale_score()).unwrap();
        let mut song = guitarpro::Song::default();
        song.read_gp5(&bytes)
            .expect("guitarpro should parse what we wrote");
        assert_eq!(song.name, "Scale");
    }

    #[test]
    fn non_ascii_track_names_round_trip() {
        let mut score = scale_score();
        score.parts[0].name = Some("Flöte".to_string());
        let reread = round_trip(&score);
        assert_eq!(reread.parts[0].name.as_deref(), Some("Flöte"));
        assert_eq!(first_voice(&reread, 0).len(), 4);
    }

    #[test]
    fn transposing_part_is_written_at_sounding_pitch() {
        let mut score = scale_score();
        // Written D major on a B-flat instrument: C4 sounds B-flat 3.
        score.parts[0].instrument.transposition = scores_core::Transposition::from_chromatic(-2);
        score.parts[0].measures[0].attributes.key_signature = Some(KeySignature {
            fifths: 2,
            mode: Mode::Major,
        });
        let reread = round_trip(&score);
        assert!(reread.parts[0].instrument.transposition.is_none());
        assert_eq!(
            reread.parts[0].measures[0].attributes.key_signature,
            Some(KeySignature {
                fifths: 0,
                mode: Mode::Major,
            })
        );
        let keys: Vec<i32> = first_voice(&reread, 0)
            .iter()
            .map(|e| match e {
                Event::Note(n) => n.pitch.to_midi_number(),
                _ => panic!("expected a note"),
            })
            .collect();
        assert_eq!(keys, [58, 60, 62, 63]);
    }

    #[test]
    fn round_trips_pitches_and_durations() {
        let original = scale_score();
        let bytes = GuitarProFormat.write(&original).unwrap();
        let reread = GuitarProFormat.read(&bytes).unwrap();

        assert_eq!(reread.title, original.title);
        assert_eq!(reread.composer, original.composer);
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
            assert_eq!(a.pitch.to_midi_number(), b.pitch.to_midi_number());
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

        let bytes = GuitarProFormat.write(&score).unwrap();
        let reread = GuitarProFormat.read(&bytes).unwrap();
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
        // Open low E string - guaranteed playable, so fret-assignment
        // fallback clamping can't change the pitch out from under the test.
        let bass_events = vec![Event::Note(Note::new(
            Pitch::new(Step::E, 0, 2),
            Duration::new(NoteValue::Whole),
            Tie::None,
        ))];
        score.parts[0].measures[0].voices.push(scores_core::Voice {
            staff: 0,
            number: 2,
            events: bass_events,
        });

        let bytes = GuitarProFormat.write(&score).unwrap();
        let reread = GuitarProFormat.read(&bytes).unwrap();
        let voices = &reread.parts[0].measures[0].voices;
        assert_eq!(voices.len(), 2);

        let voice2 = voices.iter().find(|v| v.number == 2).unwrap();
        let Event::Note(bass) = &voice2.events[0] else {
            panic!()
        };
        assert_eq!(bass.pitch.step, Step::E);
        assert_eq!(bass.pitch.octave, 2);
    }

    #[test]
    fn note_effects_and_repeats_round_trip() {
        let mut score = scale_score();
        score.parts[0].measures[0].barline.repeat_start = true;
        score.parts[0].measures[0].barline.repeat_end = Some(3);

        let mut accented = Note::new(
            Pitch::new(Step::G, 0, 4),
            Duration::new(NoteValue::Quarter),
            Tie::None,
        );
        accented.articulations.push(Articulation::Accent);
        accented.ornaments.push(Ornament::TrillMark);
        score.parts[0].measures[0].voices[0]
            .events
            .push(Event::Note(accented));

        let bytes = GuitarProFormat.write(&score).unwrap();
        let reread = GuitarProFormat.read(&bytes).unwrap();
        let measure = &reread.parts[0].measures[0];

        assert!(measure.barline.repeat_start);
        assert_eq!(measure.barline.repeat_end, Some(3));

        let Event::Note(last) = measure.voices[0].events.last().unwrap() else {
            panic!()
        };
        assert!(last.articulations.contains(&Articulation::Accent));
        assert!(last.ornaments.contains(&Ornament::TrillMark));
    }

    #[test]
    fn dynamics_round_trip_as_velocity_changes() {
        let mut score = scale_score();
        let mut notes: Vec<Note> = [Step::C, Step::D, Step::E, Step::F]
            .iter()
            .map(|&step| quarter(step, 4))
            .collect();
        notes[0].dynamic = Some(Dynamic::P);
        notes[2].dynamic = Some(Dynamic::Mf);
        notes[3].dynamic = Some(Dynamic::Sfz);
        let mut after = quarter(Step::G, 4);
        after.dynamic = None;
        score.parts[0].measures[0].voices[0].events = notes.into_iter().map(Event::Note).collect();
        score.parts[0].measures.push(Measure::single_voice(
            2,
            MeasureAttributes::default(),
            vec![Event::Note(after), Event::Note(quarter(Step::A, 4))],
        ));

        let reread = round_trip(&score);
        let dynamics: Vec<Option<Dynamic>> = (0..2)
            .flat_map(|m| first_voice(&reread, m).iter())
            .map(|e| match e {
                Event::Note(n) => n.dynamic.clone(),
                _ => panic!("expected notes only"),
            })
            .collect();
        // sfz becomes a single fff note, then the level falls back to mf -
        // carried across the barline.
        assert_eq!(
            dynamics,
            vec![
                Some(Dynamic::P),
                None,
                Some(Dynamic::Mf),
                Some(Dynamic::Fff),
                Some(Dynamic::Mf),
                None
            ]
        );
    }

    #[test]
    fn no_dynamics_stay_unmarked() {
        let reread = round_trip(&scale_score());
        assert!(first_voice(&reread, 0).iter().all(|e| match e {
            Event::Note(n) => n.dynamic.is_none(),
            _ => true,
        }));
    }

    #[test]
    fn articulations_and_ornaments_round_trip() {
        let mut score = scale_score();
        let mut a = quarter(Step::C, 4);
        a.articulations = vec![Articulation::StrongAccent, Articulation::Staccato];
        a.ornaments = vec![Ornament::Tremolo(2)];
        let mut b = quarter(Step::D, 4);
        b.articulations = vec![Articulation::Scoop, Articulation::Falloff];
        b.ornaments = vec![Ornament::WavyLine];
        let mut c = quarter(Step::E, 4);
        c.articulations = vec![Articulation::Plop, Articulation::Doit];
        c.ornaments = vec![Ornament::TrillMark, Ornament::Tremolo(3)];
        let mut d = quarter(Step::F, 4);
        d.ornaments = vec![Ornament::Tremolo(1)];
        let expected = vec![a, b, c, d];
        score.parts[0].measures[0].voices[0].events =
            expected.iter().cloned().map(Event::Note).collect();

        let reread = round_trip(&score);
        let events = first_voice(&reread, 0);
        assert_eq!(events.len(), expected.len());
        for (event, want) in events.iter().zip(&expected) {
            let Event::Note(got) = event else { panic!() };
            let mut got_articulations = got.articulations.clone();
            let mut want_articulations = want.articulations.clone();
            got_articulations.sort_by_key(|a| format!("{a:?}"));
            want_articulations.sort_by_key(|a| format!("{a:?}"));
            assert_eq!(got_articulations, want_articulations);
            assert_eq!(got.ornaments, want.ornaments);
        }
    }

    #[test]
    fn grace_notes_round_trip() {
        let mut score = scale_score();
        let mut grace = Note::new(
            Pitch::new(Step::E, 0, 4),
            Duration::new(NoteValue::Sixteenth),
            Tie::None,
        );
        grace.grace = true;
        let mut grace_32nd = Note::new(
            Pitch::new(Step::A, 0, 4),
            Duration::new(NoteValue::ThirtySecond),
            Tie::None,
        );
        grace_32nd.grace = true;
        let mut grace_24th = Note::new(
            Pitch::new(Step::B, 0, 4),
            Duration {
                base: NoteValue::Sixteenth,
                dots: 0,
                tuplet: Some(Tuplet {
                    actual: 3,
                    normal: 2,
                }),
            },
            Tie::None,
        );
        grace_24th.grace = true;
        let expected = vec![
            Event::Note(grace),
            Event::Note(quarter(Step::F, 4)),
            Event::Note(quarter(Step::G, 4)),
            Event::Note(grace_32nd),
            Event::Note(quarter(Step::G, 4)),
            Event::Note(grace_24th),
            Event::Note(quarter(Step::C, 5)),
            Event::Rest(Rest::new(Duration::new(NoteValue::Quarter))),
        ];
        score.parts[0].measures[0].voices[0].events = expected.clone();

        let reread = round_trip(&score);
        // The strings and frets the writer picked aren't the point here.
        let mut events = first_voice(&reread, 0).to_vec();
        for note in events.iter_mut().flat_map(Event::notes_mut) {
            note.tab = None;
        }
        assert_eq!(events, expected);
    }

    #[test]
    fn tablature_tuning_and_capo_round_trip() {
        let mut score = scale_score();
        // Drop D, capo on the 2nd fret.
        let tuning: Vec<Pitch> = [64, 59, 55, 50, 45, 38]
            .into_iter()
            .map(|midi| Pitch::from_midi_number(midi, false))
            .collect();
        score.parts[0].tuning = tuning.clone();
        score.parts[0].capo = 2;
        // E4 on the B string's 5th fret (not the open high E), and D2 on
        // the open low string.
        let mut e = quarter(Step::E, 4);
        e.tab = Some(scores_core::TabPosition { string: 2, fret: 5 });
        let mut d = Note::new(
            Pitch::new(Step::D, 0, 2),
            Duration::new(NoteValue::Quarter),
            Tie::None,
        );
        d.tab = Some(scores_core::TabPosition { string: 6, fret: 0 });
        let events = vec![
            Event::Note(e),
            Event::Note(d),
            Event::Rest(Rest::new(Duration::new(NoteValue::Half))),
        ];
        score.parts[0].measures[0].voices[0].events = events.clone();
        let mut losses = LossReport::new();
        let bytes = GuitarProFormat
            .write_reporting(&score, &mut losses)
            .unwrap();
        assert_eq!(
            losses.get("tablature positions the track can't play, placed anew"),
            0
        );
        let reread = GuitarProFormat.read(&bytes).unwrap();
        assert_eq!(reread.parts[0].tuning, tuning);
        assert_eq!(reread.parts[0].capo, 2);
        assert_eq!(first_voice(&reread, 0), events.as_slice());
    }

    #[test]
    fn chord_symbols_round_trip() {
        let symbol = |text: &str| ChordSymbol::parse(text).unwrap();
        let mut score = scale_score();
        let mut events = vec![
            Event::Note(quarter(Step::C, 4)),
            Event::Rest(Rest::new(Duration::new(NoteValue::Quarter))),
            Event::Chord(vec![quarter(Step::C, 4), quarter(Step::E, 4)]),
            Event::Note(quarter(Step::G, 4)),
        ];
        events[0].set_chord_symbol(Some(symbol("Cmaj7")));
        events[1].set_chord_symbol(Some(symbol("Am/G")));
        events[2].set_chord_symbol(Some(symbol("F#m7b5")));
        events[3].set_chord_symbol(Some(symbol("G7b9")));
        score.parts[0].measures[0].voices[0].events = events.clone();

        let reread = round_trip(&score);
        let got: Vec<_> = first_voice(&reread, 0)
            .iter()
            .map(|e| e.chord_symbol().cloned())
            .collect();
        let want: Vec<_> = events.iter().map(|e| e.chord_symbol().cloned()).collect();
        assert_eq!(got, want);
    }

    #[test]
    fn unnamed_chords_fall_back_to_structured_fields() {
        let symbol = ChordSymbol {
            root: ChordRoot::new(Step::B, -1),
            kind: ChordKind::MinorNinth,
            bass: Some(ChordRoot::new(Step::F, 0)),
        };
        let mut chord = convert::symbol_to_chord(&symbol);
        chord.name.clear();
        assert_eq!(convert::chord_to_symbol(&chord), Some(symbol));
    }

    #[test]
    fn endings_barlines_and_navigation_round_trip() {
        let mut score = scale_score();
        let template = score.parts[0].measures[0].clone();
        let barlines = [
            Barline {
                repeat_start: true,
                ..Barline::default()
            },
            // A closed three-measure 1st ending...
            Barline {
                ending: Some(Ending {
                    numbers: vec![1],
                    measures: 3,
                    closed: true,
                }),
                ..Barline::default()
            },
            Barline::default(),
            Barline {
                repeat_end: Some(2),
                ..Barline::default()
            },
            // ...and an open one-measure 2nd ending.
            Barline {
                kind: BarlineType::LightLight,
                ending: Some(Ending {
                    numbers: vec![2],
                    measures: 1,
                    closed: false,
                }),
                ..Barline::default()
            },
            Barline::default(),
            Barline {
                repeat_start: true,
                ..Barline::default()
            },
            // A closed one-measure 1st ending...
            Barline {
                repeat_end: Some(2),
                ending: Some(Ending {
                    numbers: vec![1],
                    measures: 1,
                    closed: true,
                }),
                ..Barline::default()
            },
            // ...and an open two-measure 2nd ending.
            Barline {
                ending: Some(Ending {
                    numbers: vec![2],
                    measures: 2,
                    closed: false,
                }),
                ..Barline::default()
            },
            Barline::default(),
        ];
        let navigation = [
            vec![Navigation::Segno],
            vec![],
            vec![Navigation::ToCoda],
            vec![],
            vec![Navigation::DalSegnoAlCoda],
            vec![Navigation::Coda],
            vec![],
            vec![],
            vec![],
            vec![],
        ];
        score.parts[0].measures = barlines
            .iter()
            .zip(navigation.clone())
            .enumerate()
            .map(|(i, (barline, navigation))| Measure {
                number: i as u32 + 1,
                attributes: if i == 0 {
                    template.attributes.clone()
                } else {
                    MeasureAttributes::default()
                },
                barline: barline.clone(),
                navigation,
                ..template.clone()
            })
            .collect();

        let bytes = GuitarProFormat.write(&score).unwrap();
        let mut song = guitarpro::Song::default();
        song.read_gp5(&bytes).unwrap();
        let masks: Vec<u8> = song
            .measure_headers
            .iter()
            .map(|h| h.repeat_alternative)
            .collect();
        assert_eq!(masks, vec![0, 1, 1, 1, 2, 0, 0, 1, 2, 2]);
        // Guitar Pro counts repeats, not playthroughs.
        assert_eq!(song.measure_headers[3].repeat_close, 1);

        let reread = GuitarProFormat.read(&bytes).unwrap();
        for (i, measure) in reread.parts[0].measures.iter().enumerate() {
            assert_eq!(measure.barline, barlines[i], "barline of measure {}", i + 1);
            assert_eq!(
                measure.navigation,
                navigation[i],
                "navigation of measure {}",
                i + 1
            );
        }
    }

    #[test]
    fn all_navigation_marks_of_a_measure_round_trip() {
        let mut score = scale_score();
        score.parts[0].measures[0].navigation = vec![Navigation::Segno, Navigation::ToCoda];
        let bytes = GuitarProFormat.write(&score).unwrap();
        let reread = GuitarProFormat.read(&bytes).unwrap();
        assert_eq!(
            reread.parts[0].measures[0].navigation,
            vec![Navigation::Segno, Navigation::ToCoda]
        );
    }

    /// The scale score repeated over `count` measures.
    fn scale_measures(count: usize) -> Score {
        let mut score = scale_score();
        let first = score.parts[0].measures[0].clone();
        for i in 1..count {
            let mut measure = first.clone();
            measure.number = (i + 1) as u32;
            measure.attributes = MeasureAttributes::default();
            score.parts[0].measures.push(measure);
        }
        score
    }

    fn tempos(score: &Score) -> Vec<Option<f32>> {
        score.parts[0]
            .measures
            .iter()
            .map(|m| m.attributes.tempo.map(|t| t.bpm))
            .collect()
    }

    #[test]
    fn tempo_changes_round_trip() {
        let mut score = scale_measures(5);
        score.parts[0].measures[0].attributes.tempo = Some(Tempo { bpm: 96.0 });
        score.parts[0].measures[2].attributes.tempo = Some(Tempo { bpm: 72.0 });
        // The same tempo again is no change.
        score.parts[0].measures[3].attributes.tempo = Some(Tempo { bpm: 72.0 });
        // Beyond what a GP tempo change can hold.
        score.parts[0].measures[4].attributes.tempo = Some(Tempo { bpm: 300.0 });
        let back = round_trip(&score);
        assert_eq!(
            tempos(&back),
            vec![Some(96.0), None, Some(72.0), None, Some(255.0)]
        );
    }

    #[test]
    fn a_tempo_change_inside_a_measure_starts_the_next_one() {
        let bytes = GuitarProFormat.write(&scale_measures(3)).unwrap();
        let mut song = guitarpro::Song::default();
        song.read_gp5(&bytes).unwrap();
        song.tracks[0].measures[0].voices[0].beats[2]
            .effect
            .mix_table_change = Some(guitarpro::model::legacy::mix_table::MixTableChange {
            tempo: Some(guitarpro::model::legacy::mix_table::MixTableItem {
                value: 80,
                ..Default::default()
            }),
            hide_tempo: false,
            ..Default::default()
        });
        let bytes = song.write((5, 0, 0), None).unwrap();
        let back = GuitarProFormat.read(&bytes).unwrap();
        assert_eq!(tempos(&back), vec![Some(120.0), Some(80.0), None]);
    }

    #[test]
    fn instruments_round_trip_on_their_own_melodic_channels() {
        let mut score = scale_score();
        let template = score.parts[0].clone();
        score.parts = (0..11u8)
            .map(|i| {
                let mut part = template.clone();
                part.id = format!("P{}", i + 1);
                part.instrument.midi_program = Some(40 + i);
                part
            })
            .collect();
        score.parts[0].instrument.midi_program = None;

        let bytes = GuitarProFormat.write(&score).unwrap();
        let mut song = guitarpro::Song::default();
        song.read_gp5(&bytes).unwrap();
        // Channels 1-9 and 11-12 in turn, skipping 10 (the drum kit's).
        let programs: Vec<i32> = song.channels[..12].iter().map(|c| c.instrument).collect();
        // Unset: Guitar Pro's default, a steel-string guitar.
        assert_eq!(
            programs,
            vec![25, 41, 42, 43, 44, 45, 46, 47, 48, 25, 49, 50]
        );
        assert!(song.tracks.iter().all(|t| !t.percussion_track));

        let back = GuitarProFormat.read(&bytes).unwrap();
        let read: Vec<Option<u8>> = back
            .parts
            .iter()
            .map(|p| p.instrument.midi_program)
            .collect();
        let mut expected: Vec<Option<u8>> = (0..11u8).map(|i| Some(40 + i)).collect();
        expected[0] = Some(25);
        assert_eq!(read, expected);
    }

    #[test]
    fn drum_parts_round_trip_as_drum_tracks() {
        let key = |midi: i32| {
            Note::new(
                Pitch::from_midi_number(midi, false),
                Duration::new(NoteValue::Quarter),
                Tie::None,
            )
        };
        let mut score = scale_score();
        score.parts[0].instrument.midi_program = Some(29);
        let mut drums = score.parts[0].clone();
        drums.id = "P2".to_string();
        drums.name = Some("Drums".to_string());
        drums.instrument.midi_program = None;
        drums.measures[0].attributes.clef = Some(Clef::Percussion);
        // Bass drum, snare, bass drum + closed hi-hat, crash: keys far
        // beyond a guitar's frets.
        drums.measures[0].voices[0].events = vec![
            Event::Note(key(36)),
            Event::Note(key(38)),
            Event::Chord(vec![key(36), key(42)]),
            Event::Note(key(49)),
        ];
        score.parts.push(drums);

        let bytes = GuitarProFormat.write(&score).unwrap();
        let mut song = guitarpro::Song::default();
        song.read_gp5(&bytes).unwrap();
        let track = &song.tracks[1];
        assert!(track.percussion_track);
        assert_eq!(song.channels[track.channel_index].channel, 9);
        assert!(track.strings.iter().all(|&(_, tuning)| tuning == 0));
        assert!(!song.tracks[0].percussion_track);

        let back = GuitarProFormat.read(&bytes).unwrap();
        let keys: Vec<Vec<i32>> = back.parts[1].measures[0].voices[0]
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
            .collect();
        assert_eq!(keys, vec![vec![36], vec![38], vec![36, 42], vec![49]]);
        assert_eq!(
            back.parts[1].measures[0].attributes.clef,
            Some(Clef::Percussion)
        );
        assert_eq!(back.parts[1].instrument.midi_program, None);
        assert_eq!(back.parts[0].measures[0].attributes.clef, None);
        assert_eq!(back.parts[0].instrument.midi_program, Some(29));
    }

    #[test]
    fn dead_notes_round_trip_as_cross_noteheads() {
        let cross = |mut note: Note| {
            note.notehead = Notehead::Cross;
            note
        };
        let mut score = scale_score();
        let mut grace = cross(quarter(Step::G, 4));
        grace.grace = true;
        let mut tied_from = cross(quarter(Step::E, 4));
        tied_from.tie = Tie::Start;
        let mut tied_into = cross(quarter(Step::E, 4));
        tied_into.tie = Tie::Stop;
        score.parts[0].measures[0].voices[0].events = vec![
            Event::Note(cross(quarter(Step::C, 4))),
            Event::Chord(vec![quarter(Step::D, 4), cross(quarter(Step::A, 4))]),
            Event::Note(grace),
            Event::Note(tied_from),
            Event::Note(tied_into),
        ];
        // On a drum track a cross is the drum's own notehead, not a mute.
        let mut drums = score.parts[0].clone();
        drums.id = "P2".to_string();
        drums.measures[0].attributes.clef = Some(Clef::Percussion);
        drums.measures[0].voices[0].events = vec![Event::Note(cross(Note::new(
            Pitch::from_midi_number(42, false),
            Duration::new(NoteValue::Whole),
            Tie::None,
        )))];
        score.parts.push(drums);

        let bytes = GuitarProFormat.write(&score).unwrap();
        let mut song = guitarpro::Song::default();
        song.read_gp5(&bytes).unwrap();
        let drum_note = &song.tracks[1].measures[0].voices[0].beats[0].notes[0];
        assert!(matches!(drum_note.kind, guitarpro::NoteType::Normal));

        let back = GuitarProFormat.read(&bytes).unwrap();
        let heads: Vec<(Notehead, bool)> = first_voice(&back, 0)
            .iter()
            .flat_map(|e| match e {
                Event::Note(n) => vec![(n.notehead, n.grace)],
                Event::Chord(notes) => {
                    let mut notes: Vec<&Note> = notes.iter().collect();
                    notes.sort_by_key(|n| n.pitch.to_midi_number());
                    notes.iter().map(|n| (n.notehead, n.grace)).collect()
                }
                Event::Rest(_) => Vec::new(),
            })
            .collect();
        assert_eq!(
            heads,
            vec![
                (Notehead::Cross, false),
                (Notehead::Normal, false),
                (Notehead::Cross, false),
                (Notehead::Cross, true),
                (Notehead::Cross, false),
                // Tied into: it only sustains, so it isn't dead.
                (Notehead::Normal, false),
            ]
        );
    }

    #[test]
    fn slurs_round_trip_as_hammer_ons() {
        let slurred = |step, slur| {
            let mut note = quarter(step, 4);
            note.slur = slur;
            Event::Note(note)
        };
        let mut chord = vec![quarter(Step::C, 5), quarter(Step::E, 5)];
        chord[0].slur = Slur::Stop;
        let mut score = scale_measures(2);
        // C-D under one slur, E-F | G across the barline (F ending one
        // and starting the next), then G to a chord.
        score.parts[0].measures[0].voices[0].events = vec![
            slurred(Step::C, Slur::Start),
            slurred(Step::D, Slur::Stop),
            slurred(Step::E, Slur::Start),
            slurred(Step::F, Slur::None),
        ];
        score.parts[0].measures[1].voices[0].events = vec![
            slurred(Step::G, Slur::StopStart),
            Event::Chord(chord),
            slurred(Step::A, Slur::None),
            slurred(Step::B, Slur::None),
        ];

        let bytes = GuitarProFormat.write(&score).unwrap();
        let mut song = guitarpro::Song::default();
        song.read_gp5(&bytes).unwrap();
        let hammers: Vec<bool> = song.tracks[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices[0].beats)
            .map(|b| b.notes.iter().any(|n| n.effect.hammer))
            .collect();
        assert_eq!(
            hammers,
            vec![true, false, true, true, true, false, false, false]
        );

        let back = GuitarProFormat.read(&bytes).unwrap();
        let slurs: Vec<Slur> = (0..2)
            .flat_map(|m| first_voice(&back, m))
            .map(|e| match e {
                Event::Note(n) => n.slur,
                Event::Chord(notes) => notes
                    .iter()
                    .find(|n| n.slur != Slur::None)
                    .map_or(Slur::None, |n| n.slur),
                Event::Rest(_) => Slur::None,
            })
            .collect();
        // E-F-G-chord is one hammer-on run, so one slur.
        assert_eq!(
            slurs,
            vec![
                Slur::Start,
                Slur::Stop,
                Slur::Start,
                Slur::None,
                Slur::None,
                Slur::Stop,
                Slur::None,
                Slur::None,
            ]
        );
    }

    fn reported_write(score: &Score) -> (Vec<u8>, LossReport) {
        let mut losses = LossReport::new();
        let bytes = GuitarProFormat.write_reporting(score, &mut losses).unwrap();
        (bytes, losses)
    }

    fn reported_read(bytes: &[u8]) -> LossReport {
        let mut losses = LossReport::new();
        GuitarProFormat.read_reporting(bytes, &mut losses).unwrap();
        losses
    }

    #[test]
    fn a_plain_score_loses_nothing() {
        let (bytes, losses) = reported_write(&scale_measures(3));
        assert!(losses.is_empty(), "{losses}");
        let losses = reported_read(&bytes);
        assert!(losses.is_empty(), "{losses}");
    }

    #[test]
    fn reports_what_writing_drops() {
        let mut score = scale_measures(2);
        let events = &mut score.parts[0].measures[0].voices[0].events;
        let Event::Note(note) = &mut events[0] else {
            panic!("expected a note")
        };
        note.fermata = true;
        note.wedge = Some(scores_core::Wedge::CrescendoStart);
        note.articulations.push(Articulation::Tenuto);
        // C8: above the high E string's 24th fret.
        let Event::Note(note) = &mut events[1] else {
            panic!("expected a note")
        };
        note.pitch = Pitch::new(Step::C, 0, 8);
        // A grace note before a rest.
        let mut grace = quarter(Step::D, 4);
        grace.grace = true;
        events[2] = Event::Note(grace);
        events.insert(3, Event::Rest(Rest::new(Duration::new(NoteValue::Quarter))));
        events.truncate(4);
        // A third voice.
        let voice = score.parts[0].measures[0].voices[0].clone();
        for number in [2, 3] {
            score.parts[0].measures[0].voices.push(scores_core::Voice {
                number,
                ..voice.clone()
            });
        }
        score.parts[0].measures[1].attributes.tempo = Some(Tempo { bpm: 300.0 });

        let (_, losses) = reported_write(&score);
        // Each in both written voices; the third's are lost with it.
        assert_eq!(losses.get("fermatas"), 2, "{losses}");
        assert_eq!(losses.get("hairpins"), 2, "{losses}");
        assert_eq!(
            losses.get("articulations without a Guitar Pro equivalent"),
            2,
            "{losses}"
        );
        assert_eq!(losses.get("notes beyond fret 24, clamped"), 2, "{losses}");
        assert_eq!(losses.get("grace notes before a rest"), 2, "{losses}");
        assert_eq!(losses.get("extra voices"), 1, "{losses}");
        assert_eq!(
            losses.get("tempo changes above 255 BPM, clamped"),
            1,
            "{losses}"
        );
    }

    #[test]
    fn reports_unsupported_tuplets_and_dynamics() {
        let mut score = scale_score();
        let duplet = Duration {
            base: NoteValue::Eighth,
            dots: 0,
            tuplet: Some(Tuplet {
                actual: 2,
                normal: 3,
            }),
        };
        let triplet = Duration {
            tuplet: Some(Tuplet {
                actual: 3,
                normal: 2,
            }),
            ..duplet
        };
        let mut events = Vec::new();
        for duration in [duplet, duplet, triplet, triplet, triplet] {
            let mut note = quarter(Step::E, 4);
            note.duration = duration;
            events.push(Event::Note(note));
        }
        let Event::Note(first) = &mut events[0] else {
            unreachable!()
        };
        first.dynamic = Some(Dynamic::Sfz);
        let Event::Note(second) = &mut events[1] else {
            unreachable!()
        };
        // Guitar Pro's starting level.
        second.dynamic = Some(Dynamic::F);
        score.parts[0].measures[0].voices[0].events = events;

        let (_, losses) = reported_write(&score);
        assert_eq!(
            losses.get("tuplets without a Guitar Pro equivalent"),
            1,
            "{losses}"
        );
        assert_eq!(
            losses.get("sf and fp dynamics, written as velocity changes"),
            1
        );
        assert_eq!(losses.get("dynamics repeating the current level"), 1);
    }

    #[test]
    fn reports_what_reading_drops() {
        let (bytes, _) = reported_write(&scale_measures(2));
        let mut song = guitarpro::Song::default();
        song.read_gp5(&bytes).unwrap();
        song.artist = "The Band".to_string();
        song.album = "Live".to_string();
        let beats = &mut song.tracks[0].measures[0].voices[0].beats;
        let effect = &mut beats[1].notes[0].effect;
        effect.palm_mute = true;
        effect.right_hand_finger = guitarpro::Fingering::Index;
        beats[2].notes[0].effect.let_ring = true;
        beats[3].notes[0].effect.harmonic = Some(HarmonicEffect {
            kind: guitarpro::HarmonicType::Pinch,
            ..HarmonicEffect::default()
        });
        let bytes = song.write((5, 0, 0), None).unwrap();

        let losses = reported_read(&bytes);
        assert_eq!(
            losses.get("credits beyond title, subtitle, composer, lyricist and copyright"),
            2,
            "{losses}"
        );
        assert_eq!(losses.get("palm mutes"), 1, "{losses}");
        assert_eq!(losses.get("let ring marks"), 1, "{losses}");
        assert_eq!(losses.get("right-hand fingerings"), 1, "{losses}");
        assert_eq!(
            losses.get("harmonics other than natural ones"),
            1,
            "{losses}"
        );
    }

    fn note_mut(score: &mut Score, measure: usize, index: usize) -> &mut Note {
        match &mut score.parts[0].measures[measure].voices[0].events[index] {
            Event::Note(note) => note,
            Event::Chord(notes) => &mut notes[0],
            Event::Rest(_) => panic!("expected a note"),
        }
    }

    fn note_at(score: &Score, measure: usize, index: usize) -> &Note {
        &first_voice(score, measure)[index].notes()[0]
    }

    fn lyric(verse: u8, text: &str, syllabic: Syllabic, extend: bool) -> Lyric {
        Lyric {
            verse,
            text: text.to_string(),
            syllabic,
            extend,
            label: None,
        }
    }

    #[test]
    fn credits_lyrics_rehearsal_marks_and_texts_round_trip() {
        let mut score = scale_measures(3);
        score.credits = Credits {
            subtitle: Some("Live".to_string()),
            lyricist: Some("A. Poet".to_string()),
            arranger: None,
            copyright: Some("(c) 2026".to_string()),
        };
        // Lyrics skip the rest.
        score.parts[0].measures[0].voices[0].events[2] =
            Event::Rest(Rest::new(Duration::new(NoteValue::Quarter)));
        note_mut(&mut score, 0, 0)
            .lyrics
            .push(lyric(1, "Hel", Syllabic::Begin, false));
        note_mut(&mut score, 0, 1)
            .lyrics
            .push(lyric(1, "lo", Syllabic::End, true));
        note_mut(&mut score, 1, 0)
            .lyrics
            .push(lyric(1, "my dear", Syllabic::Single, false));
        // A second verse from the third measure on.
        note_mut(&mut score, 2, 1)
            .lyrics
            .push(lyric(2, "la", Syllabic::Single, false));
        score.parts[0].measures[1].rehearsal_mark = Some("A".to_string());
        score.parts[0].measures[1].directions.push(Direction {
            position: 1.0,
            text: "dolce".to_string(),
            placement: Placement::Above,
            staff: 0,
        });

        let (bytes, losses) = reported_write(&score);
        assert!(losses.is_empty(), "{losses}");
        let losses = reported_read(&bytes);
        assert!(losses.is_empty(), "{losses}");
        let reread = GuitarProFormat.read(&bytes).unwrap();
        assert_eq!(reread.credits, score.credits);
        let lyrics = |score: &Score| -> Vec<Vec<Lyric>> {
            score.parts[0]
                .measures
                .iter()
                .flat_map(|m| &m.voices[0].events)
                .map(|e| {
                    e.notes()
                        .first()
                        .map(|n| n.lyrics.clone())
                        .unwrap_or_default()
                })
                .collect()
        };
        assert_eq!(lyrics(&reread), lyrics(&score));
        let marks: Vec<_> = reread.parts[0]
            .measures
            .iter()
            .map(|m| m.rehearsal_mark.clone())
            .collect();
        assert_eq!(marks, vec![None, Some("A".to_string()), None]);
        assert_eq!(
            reread.parts[0].measures[1].directions,
            score.parts[0].measures[1].directions
        );
    }

    #[test]
    fn techniques_strums_slides_and_ottavas_round_trip() {
        let mut score = scale_measures(2);
        let glissando = SpannerKind::Glissando { wavy: false };
        let first = note_mut(&mut score, 0, 0);
        first.technical.push(Technical::Fingering(2));
        first.spanners.push(Spanner::start(glissando.clone()));
        let second = note_mut(&mut score, 0, 1);
        second.technical.push(Technical::Harmonic);
        second.spanners.push(Spanner::stop(glissando.clone()));
        let third = note_mut(&mut score, 0, 2);
        third.technical.push(Technical::DownBow);
        third.spanners.push(Spanner::start(SpannerKind::Ottava(1)));
        let fourth = note_mut(&mut score, 0, 3);
        fourth.technical.push(Technical::UpBow);
        fourth.arpeggio = Some(Arpeggio::Down);
        // The ottava goes on over the barline; under a slur, the slide is
        // a legato one.
        let next = note_mut(&mut score, 1, 1);
        next.spanners.push(Spanner::stop(SpannerKind::Ottava(1)));
        next.spanners.push(Spanner::start(glissando.clone()));
        next.slur = Slur::Start;
        next.arpeggio = Some(Arpeggio::Up);
        let last = note_mut(&mut score, 1, 2);
        last.spanners.push(Spanner::stop(glissando));
        last.slur = Slur::Stop;

        let (bytes, losses) = reported_write(&score);
        assert!(losses.is_empty(), "{losses}");
        let reread = GuitarProFormat.read(&bytes).unwrap();
        for (measure, index) in [(0, 0), (0, 1), (0, 2), (0, 3), (1, 0), (1, 1), (1, 2)] {
            let (written, read) = (
                note_at(&score, measure, index),
                note_at(&reread, measure, index),
            );
            assert_eq!(read.technical, written.technical, "{measure}/{index}");
            assert_eq!(read.spanners, written.spanners, "{measure}/{index}");
            assert_eq!(read.arpeggio, written.arpeggio, "{measure}/{index}");
            assert_eq!(read.slur, written.slur, "{measure}/{index}");
        }
    }

    #[test]
    fn reports_marks_guitar_pro_has_no_place_for() {
        let mut score = scale_score();
        score.credits.arranger = Some("Someone".to_string());
        let note = note_mut(&mut score, 0, 0);
        note.technical.push(Technical::Fingering(5));
        note.technical.push(Technical::StringNumber(2));
        note.spanners.push(Spanner {
            kind: SpannerKind::Glissando { wavy: true },
            edge: SpanEdge::Start,
        });
        note.lyrics.push(Lyric {
            label: Some("1.".to_string()),
            ..lyric(6, "la", Syllabic::Single, false)
        });
        score.parts[0].measures[0].directions.push(Direction {
            position: 0.5,
            text: "rit.".to_string(),
            placement: Placement::Below,
            staff: 0,
        });

        let (_, losses) = reported_write(&score);
        assert_eq!(losses.get("arrangers"), 1, "{losses}");
        assert_eq!(
            losses.get("fingerings past the little finger"),
            1,
            "{losses}"
        );
        assert_eq!(losses.get("string numbers"), 1, "{losses}");
        assert_eq!(
            losses.get("wavy glissandos, written straight"),
            1,
            "{losses}"
        );
        assert_eq!(losses.get("lyric verses beyond the fifth"), 1, "{losses}");
        assert_eq!(losses.get("lyric labels"), 1, "{losses}");
        assert_eq!(
            losses.get("text directions between beats, moved to one"),
            1,
            "{losses}"
        );
        assert_eq!(
            losses.get("text directions below the staff, written above"),
            1,
            "{losses}"
        );
    }

    #[test]
    fn reads_guitar_pro_7_files() {
        let (bytes, _) = reported_write(&scale_measures(2));
        let mut song = guitarpro::Song::default();
        song.read_gp5(&bytes).unwrap();
        song.tracks[0].short_name = "Gtr.".to_string();
        song.tracks[0].measures[0].voices[0].beats[0].notes[0]
            .effect
            .ornament = Some("UpperMordent".to_string());
        let gp7 = song.write_gp().unwrap();

        let reread = GuitarProFormat.read(&gp7).unwrap();
        let pitches = |score: &Score| -> Vec<Pitch> {
            score.parts[0]
                .measures
                .iter()
                .flat_map(|m| &m.voices[0].events)
                .flat_map(|e| e.notes().iter().map(|n| n.pitch))
                .collect()
        };
        assert_eq!(pitches(&reread), pitches(&scale_measures(2)));
        assert_eq!(reread.parts[0].short_name.as_deref(), Some("Gtr."));
        assert_eq!(
            note_at(&reread, 0, 0).ornaments,
            vec![Ornament::InvertedMordent]
        );
    }
}
