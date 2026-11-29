//! ABC notation plugin, built on the [`abc_parser`] crate for the actual
//! grammar (accidentals, octave marks, ties, chords, tuplets, broken rhythm,
//! decorations, comments, ...).
//!
//! The score is the first ABC tune (`X:1`); each of its
//! [`scores_core::Score::pieces`] is a further tune (`X:2`, ..., separated
//! by a blank line). As required by the ABC standard (and enforced by
//! `abc_parser`), every tune needs at least an `X:` and a `T:` header
//! field; a `T:` with no title is fine, but an entirely missing one is a
//! parse error. Each ABC voice (`V:`) is a part, unless a `%%score` directive
//! groups voices onto one staff (`(1 2)`) or one part's staves (`{RH LH}`).
//!
//! Supported in both directions:
//! - title, subtitle (second `T:`), composer (`C:`), lyricist
//!   (`C:Words: ...`), arranger (`C:arr. ...`) and copyright
//!   (`%%abc-copyright`);
//! - part names (`name=`, `snm=`), clefs (`clef=`, bare `bass` etc., and
//!   mid-tune `[K:clef=...]` changes, also partway through a measure), MIDI
//!   programs (`%%MIDI program`), multi-voice and multi-staff parts;
//! - key, meter and tempo (`Q:`, its beat counted in) and their changes
//!   (`[K:]`, `[M:]`, `[Q:]`; `[L:]` is read too);
//! - lyrics (`w:` lines, one per verse, with hyphens, extenders and a
//!   `1.~` label);
//! - text directions (`"^text"`, `"_text"`) and rehearsal marks (`[P:A]`);
//! - slurs (`(`...`)`, dotted `.(`);
//! - dynamics (`!p!`, `!mf!`, `!sfz!`, ...) and hairpins (`!<(!`/
//!   `!crescendo(!`, `!>(!`/`!diminuendo(!`, `!<)!`/`!>)!`);
//! - articulations (`.`, `L`/`!accent!`, `!marcato!`, `!tenuto!`,
//!   `!wedge!`, `!breath!`, `!slide!`), ornaments (`T`, `M`, `P`, `~`,
//!   `!turn!`, `!invertedturn!`, `!trill(!` wavy line, `!/!` tremolos) and
//!   fermatas (`H`, also on rests);
//! - technical marks (`u`/`v` bowings, `!open!`, `!plus!`, fingerings
//!   `!0!`..`!5!`, `!thumb!` read as 0), `!arpeggio!`, and lines: ottavas
//!   (`!8va(!`...`!8va)!`, `8vb`, `15ma`, `15mb`), pedal (`!ped!`...
//!   `!ped-up!`) and glissandos (`!-(!`, wavy `!~(!`);
//! - grace notes (`{...}`, `{/...}` with a slash);
//! - chord symbols (`"Am7"C`, parsed with [`scores_core::ChordSymbol`]);
//! - barline styles (`|`, `||`, `|]`, `[|`, `.|`, `[|]`), repeats (`|:`,
//!   `:|`, `::`) and 1st/2nd endings (`|1`, `:|2`, `[1,2`);
//! - navigation marks (`S`, `O`, `!D.C.!`, `!D.S.!`, `!D.C.alfine!`,
//!   `!D.S.alcoda!`, `!fine!`, `!dacoda!`, ...), any number per measure;
//! - a transposing part's interval as the `transpose=<semitones>` playback
//!   modifier (`V:` or `K:` line). Notes and key stay written; ABC has no
//!   diatonic steps, so reading gives the nearest interval of that many
//!   semitones.
//!
//! Not expressible, so lossy: an ending's extent and closed/open hook (ABC
//! only marks where an ending begins; the reader infers a bracket running
//! up to the next `:|` (closed) or else the next `||`/`|]`-style barline
//! (open), before any following ending or `|:`, defaulting to one open
//! measure), repeat counts above 2, dashed/heavy/tick/short barline styles
//! (written as the closest ABC style), cue notes, tablature, cross-staff
//! notes, harmonics, string numbers, plain lines between notes, arpeggio
//! directions, articulations/ornaments/dynamics with no ABC decoration,
//! and marks on grace notes. See the `read` and `write` module docs for
//! the details.
//!
//! What a conversion drops or approximates is reported, per occurrence,
//! through [`FormatReader::read_reporting`] (`W:` words, symbol lines,
//! further subtitles and composers, ...) and
//! [`FormatWriter::write_reporting`] (marks with no decoration, cue notes,
//! tablature, ...).

mod accidentals;
mod read;
mod write;

use scores_core::{
    Dynamic, Format, FormatReader, FormatWriter, LossReport, Result, Score, SpanEdge, Spanner,
    SpannerKind,
};

pub struct AbcFormat;

impl FormatReader for AbcFormat {
    fn read_reporting(&self, data: &[u8], losses: &mut LossReport) -> Result<Score> {
        read::read(data, losses)
    }
}

impl FormatWriter for AbcFormat {
    fn write_reporting(&self, score: &Score, losses: &mut LossReport) -> Result<Vec<u8>> {
        write::write(score, losses)
    }
}

impl Format for AbcFormat {
    fn id(&self) -> &'static str {
        "abc"
    }

    fn name(&self) -> &'static str {
        "ABC notation"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["abc"]
    }
}

/// Maps a major key's circle-of-fifths position to its ABC tonic name.
pub(crate) const MAJOR_KEYS: [(&str, i8); 15] = [
    ("Cb", -7),
    ("Gb", -6),
    ("Db", -5),
    ("Ab", -4),
    ("Eb", -3),
    ("Bb", -2),
    ("F", -1),
    ("C", 0),
    ("G", 1),
    ("D", 2),
    ("A", 3),
    ("E", 4),
    ("B", 5),
    ("F#", 6),
    ("C#", 7),
];

pub(crate) fn fifths_to_tonic(fifths: i8) -> &'static str {
    MAJOR_KEYS
        .iter()
        .find(|(_, f)| *f == fifths)
        .map(|(name, _)| *name)
        .unwrap_or("C")
}

/// Natural minor keys, in the same circle-of-fifths order as [`MAJOR_KEYS`]
/// (each entry is the relative minor of the major key at the same index).
pub(crate) const MINOR_KEYS: [(&str, i8); 15] = [
    ("Ab", -7),
    ("Eb", -6),
    ("Bb", -5),
    ("F", -4),
    ("C", -3),
    ("G", -2),
    ("D", -1),
    ("A", 0),
    ("E", 1),
    ("B", 2),
    ("F#", 3),
    ("C#", 4),
    ("G#", 5),
    ("D#", 6),
    ("A#", 7),
];

pub(crate) fn fifths_to_tonic_minor(fifths: i8) -> &'static str {
    MINOR_KEYS
        .iter()
        .find(|(_, f)| *f == fifths)
        .map(|(name, _)| *name)
        .unwrap_or("A")
}

/// Every named [`Dynamic`] with the ABC decoration name it is written as
/// (`!mf!`). ABC 2.1 itself only lists `pppp`..`ffff`, `mp`, `mf` and
/// `sfz`; the rest use the same spelling, which abcm2ps/abcjs-style readers
/// accept as user-defined decorations. [`Dynamic::Other`] has no entry.
pub(crate) const DYNAMICS: [(Dynamic, &str); 26] = [
    (Dynamic::P, "p"),
    (Dynamic::Pp, "pp"),
    (Dynamic::Ppp, "ppp"),
    (Dynamic::Pppp, "pppp"),
    (Dynamic::Ppppp, "ppppp"),
    (Dynamic::Pppppp, "pppppp"),
    (Dynamic::F, "f"),
    (Dynamic::Ff, "ff"),
    (Dynamic::Fff, "fff"),
    (Dynamic::Ffff, "ffff"),
    (Dynamic::Fffff, "fffff"),
    (Dynamic::Ffffff, "ffffff"),
    (Dynamic::Mp, "mp"),
    (Dynamic::Mf, "mf"),
    (Dynamic::Sf, "sf"),
    (Dynamic::Sfp, "sfp"),
    (Dynamic::Sfpp, "sfpp"),
    (Dynamic::Fp, "fp"),
    (Dynamic::Rf, "rf"),
    (Dynamic::Rfz, "rfz"),
    (Dynamic::Sfz, "sfz"),
    (Dynamic::Sffz, "sffz"),
    (Dynamic::Fz, "fz"),
    (Dynamic::N, "n"),
    (Dynamic::Pf, "pf"),
    (Dynamic::Sfzp, "sfzp"),
];

/// The ABC decoration name for `dynamic`, if it has one.
pub(crate) fn dynamic_name(dynamic: &Dynamic) -> Option<&'static str> {
    DYNAMICS
        .iter()
        .find(|(d, _)| d == dynamic)
        .map(|(_, name)| *name)
}

/// The decoration name a line's start or stop is written as (`8va(`,
/// `ped`, `-)`, ...); none for a plain line or an ottava past two octaves.
pub(crate) fn spanner_name(spanner: &Spanner) -> Option<&'static str> {
    let start = spanner.edge == SpanEdge::Start;
    let pick = |start_name, stop_name| Some(if start { start_name } else { stop_name });
    match spanner.kind {
        SpannerKind::Ottava(1) => pick("8va(", "8va)"),
        SpannerKind::Ottava(-1) => pick("8vb(", "8vb)"),
        SpannerKind::Ottava(2) => pick("15ma(", "15ma)"),
        SpannerKind::Ottava(-2) => pick("15mb(", "15mb)"),
        SpannerKind::Pedal { .. } => pick("ped", "ped-up"),
        SpannerKind::Glissando { wavy: false } => pick("-(", "-)"),
        SpannerKind::Glissando { wavy: true } => pick("~(", "~)"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scores_core::{
        Articulation, BarlineType, ChordSymbol, Clef, Duration, Dynamic, Ending, Event,
        KeySignature, Lyric, Measure, MeasureAttributes, Navigation, Note, NoteValue, Ornament,
        Part, Pitch, Rest, Spanner, SpannerKind, Step, Syllabic, Technical, Tie, TimeSignature,
        Transposition, Wedge,
    };

    const TWINKLE: &str =
        "X:1\nT:Twinkle Twinkle\nC:Trad.\nM:4/4\nL:1/8\nK:C\nCC GG|AA G2|FF EE|DD C2|]\n";

    #[test]
    fn reads_a_simple_tune() {
        let score = AbcFormat.read(TWINKLE.as_bytes()).unwrap();
        assert_eq!(score.title.as_deref(), Some("Twinkle Twinkle"));
        assert_eq!(score.composer.as_deref(), Some("Trad."));
        assert_eq!(score.parts.len(), 1);

        let part = &score.parts[0];
        assert_eq!(part.measures.len(), 4);

        let first = &part.measures[0];
        assert_eq!(first.attributes.time_signature.unwrap().beats, 4);
        assert_eq!(first.attributes.key_signature.unwrap().fifths, 0);
        assert_eq!(first.voices[0].events.len(), 4);

        let Event::Note(note) = &first.voices[0].events[0] else {
            panic!("expected a note")
        };
        assert_eq!(note.pitch.step, Step::C);
        assert_eq!(note.pitch.octave, 4);
        assert_eq!(note.duration.base, NoteValue::Eighth);
    }

    /// Each note's alteration, in order, across all measures.
    fn alters(score: &Score) -> Vec<i8> {
        score.parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices[0].events)
            .filter_map(|e| match e {
                Event::Note(n) => Some(n.pitch.alter),
                _ => None,
            })
            .collect()
    }

    fn read_body(header: &str, body: &str) -> Score {
        let text = format!("X:1\nT:t\nM:4/4\nL:1/4\n{header}\n{body}\n");
        AbcFormat.read(text.as_bytes()).unwrap()
    }

    #[test]
    fn notes_take_the_key_signature() {
        // G major: F#; F major: Bb; but not in another letter.
        assert_eq!(alters(&read_body("K:G", "F G A B|")), vec![1, 0, 0, 0]);
        assert_eq!(alters(&read_body("K:F", "F G A B|")), vec![0, 0, 0, -1]);
        assert_eq!(alters(&read_body("K:Bm", "c f e B|")), vec![1, 1, 0, 0]);
    }

    #[test]
    fn accidentals_hold_for_the_bar_in_their_octave() {
        let score = read_body("K:G", "=F F f F|F4|");
        assert_eq!(alters(&score), vec![0, 0, 1, 0, 1]);
    }

    #[test]
    fn modes_give_their_key_signature() {
        // D dorian has no sharps, A mixolydian two, E phrygian none.
        let dorian = read_body("K:Ddor", "F C D E|");
        assert_eq!(
            dorian.parts[0].measures[0]
                .attributes
                .key_signature
                .unwrap()
                .fifths,
            0
        );
        assert_eq!(alters(&dorian), vec![0, 0, 0, 0]);
        assert_eq!(
            alters(&read_body("K:A Mixolydian", "F C G A|")),
            vec![1, 1, 0, 0]
        );
        assert_eq!(alters(&read_body("K:Ephr", "F C G A|")), vec![0, 0, 0, 0]);
        // A setting isn't a mode: `middle=` mustn't read as minor.
        assert_eq!(alters(&read_body("K:G middle=B", "F4|")), vec![1]);
    }

    #[test]
    fn a_tied_note_keeps_its_accidental_past_the_barline() {
        assert_eq!(
            alters(&read_body("K:C", "A2 ^F2-|F2 F2|")),
            vec![0, 1, 1, 0]
        );
    }

    #[test]
    fn inline_key_changes_apply_from_there_on() {
        assert_eq!(
            alters(&read_body("K:C", "F4|[K:D] F C F2|")),
            vec![0, 1, 1, 1]
        );
    }

    #[test]
    fn writes_naturals_and_omits_what_the_key_gives() {
        let score = read_body("K:G", "F =F F ^F|F4|");
        let written = String::from_utf8(AbcFormat.write(&score).unwrap()).unwrap();
        let body = written.lines().last().unwrap();
        assert!(body.contains("F2 =F2 F2 ^F2| F8"), "{body}");
        assert_eq!(
            alters(&AbcFormat.read(written.as_bytes()).unwrap()),
            alters(&score)
        );
    }

    #[test]
    fn round_trips_through_write_and_read() {
        let original = AbcFormat.read(TWINKLE.as_bytes()).unwrap();
        let written = AbcFormat.write(&original).unwrap();
        let reread = AbcFormat.read(&written).unwrap();

        assert_eq!(reread.title, original.title);
        assert_eq!(reread.parts.len(), original.parts.len());
        assert_eq!(
            reread.parts[0].measures.len(),
            original.parts[0].measures.len()
        );
        for (a, b) in original.parts[0]
            .measures
            .iter()
            .zip(&reread.parts[0].measures)
        {
            assert_eq!(a.voices[0].events, b.voices[0].events);
        }
    }

    #[test]
    fn transposition_round_trips_as_transpose_modifier() {
        let mut score = AbcFormat.read(TWINKLE.as_bytes()).unwrap();
        let clarinet = Transposition {
            diatonic: -1,
            chromatic: -2,
        };
        score.parts[0].instrument.transposition = clarinet;
        let written = String::from_utf8(AbcFormat.write(&score).unwrap()).unwrap();
        assert!(written.contains("K:C transpose=-2\n"), "{written}");

        let reread = AbcFormat.read(written.as_bytes()).unwrap();
        assert_eq!(reread.parts[0].instrument.transposition, clarinet);
        assert_eq!(
            reread.parts[0].measures[0].attributes.key_signature,
            score.parts[0].measures[0].attributes.key_signature
        );

        // An E-flat alto saxophone's voice line.
        let alto = "X:1\nT:Alto\nK:A\nV:1 clef=treble transpose=-9\nABcd|]\n";
        let score = AbcFormat.read(alto.as_bytes()).unwrap();
        assert_eq!(
            score.parts[0].instrument.transposition,
            Transposition {
                diatonic: -5,
                chromatic: -9,
            }
        );
    }

    #[test]
    fn multiple_parts_round_trip_as_voices() {
        let mut score = AbcFormat.read(TWINKLE.as_bytes()).unwrap();
        let mut clarinet = score.parts[0].clone();
        clarinet.name = Some("Clarinet".to_string());
        clarinet.short_name = Some("Cl.".to_string());
        clarinet.instrument.transposition = Transposition::from_chromatic(-2);
        clarinet.instrument.midi_program = Some(71);
        clarinet.measures[0].attributes.clef = Some(Clef::Bass);
        score.parts.push(clarinet);

        let written = String::from_utf8(AbcFormat.write(&score).unwrap()).unwrap();
        assert!(!written.contains("X:2"), "{written}");
        assert!(
            written.contains("V:2 name=\"Clarinet\" snm=\"Cl.\" clef=bass transpose=-2\n"),
            "{written}"
        );
        assert!(written.contains("%%MIDI program 71\n"), "{written}");
        let reread = AbcFormat.read(written.as_bytes()).unwrap();
        assert_eq!(reread.parts.len(), 2);
        let part = &reread.parts[1];
        assert_eq!(part.name.as_deref(), Some("Clarinet"));
        assert_eq!(part.short_name.as_deref(), Some("Cl."));
        assert_eq!(part.instrument, score.parts[1].instrument);
        assert_eq!(part.measures[0].attributes.clef, Some(Clef::Bass));
        assert!(reread.parts[0].instrument.transposition.is_none());
        assert_eq!(
            part.measures[0].voices[0].events,
            score.parts[1].measures[0].voices[0].events
        );
    }

    #[test]
    fn ties_and_accidentals_round_trip() {
        let text = "X:1\nT:Accidentals\nK:D\n^F2-^F2 =c2 _B2|]\n";
        let score = AbcFormat.read(text.as_bytes()).unwrap();
        let events = &score.parts[0].measures[0].voices[0].events;

        let Event::Note(first) = &events[0] else {
            panic!("expected a note")
        };
        assert_eq!(first.tie, Tie::Start);
        let Event::Note(second) = &events[1] else {
            panic!("expected a note")
        };
        assert_eq!(second.tie, Tie::Stop);
        assert_eq!(second.pitch.alter, 1);

        let written = AbcFormat.write(&score).unwrap();
        let reread = AbcFormat.read(&written).unwrap();
        assert_eq!(
            reread.parts[0].measures[0].voices[0].events,
            score.parts[0].measures[0].voices[0].events
        );
    }

    #[test]
    fn decorations_map_to_articulations_ornaments_fermata_and_navigation() {
        let text = "X:1\nT:Deco\nM:4/4\nL:1/8\nK:C\nTC2 LD2 HE2 F2 O|]\n";
        let score = AbcFormat.read(text.as_bytes()).unwrap();
        let events = &score.parts[0].measures[0].voices[0].events;

        let Event::Note(c) = &events[0] else { panic!() };
        assert!(c.ornaments.contains(&scores_core::Ornament::TrillMark));
        let Event::Note(d) = &events[1] else { panic!() };
        assert!(d.articulations.contains(&scores_core::Articulation::Accent));
        let Event::Note(e) = &events[2] else { panic!() };
        assert!(e.fermata);

        assert_eq!(
            score.parts[0].measures[0].navigation,
            vec![scores_core::Navigation::Coda]
        );

        let written = AbcFormat.write(&score).unwrap();
        let reread = AbcFormat.read(&written).unwrap();
        let reread_events = &reread.parts[0].measures[0].voices[0].events;
        let Event::Note(c2) = &reread_events[0] else {
            panic!()
        };
        assert!(c2.ornaments.contains(&scores_core::Ornament::TrillMark));
        assert_eq!(
            reread.parts[0].measures[0].navigation,
            vec![scores_core::Navigation::Coda]
        );
    }

    #[test]
    fn repeats_and_endings_round_trip() {
        let text = "X:1\nT:Rep\nM:4/4\nL:1/8\nK:C\nC2D2E2F2 |1 G2A2 :|2 B2c2 |]\n";
        let score = AbcFormat.read(text.as_bytes()).unwrap();
        assert_eq!(score.parts[0].measures.len(), 3);

        // An ending belongs to the measure it spans, not the bar before it.
        let measures = &score.parts[0].measures;
        assert_eq!(measures[0].barline.ending, None);
        assert_eq!(
            measures[1].barline.ending.as_ref().unwrap().numbers,
            vec![1]
        );
        assert_eq!(measures[1].barline.repeat_end, Some(2));
        assert_eq!(
            measures[2].barline.ending.as_ref().unwrap().numbers,
            vec![2]
        );

        let written = AbcFormat.write(&score).unwrap();
        let reread = AbcFormat.read(&written).unwrap();
        assert_eq!(reread.parts[0].measures, score.parts[0].measures);
    }

    #[test]
    fn grace_notes_round_trip() {
        let text = "X:1\nT:Grace\nM:4/4\nL:1/8\nK:C\n{AB}C2 D2 E2 F2|]\n";
        let score = AbcFormat.read(text.as_bytes()).unwrap();
        let events = &score.parts[0].measures[0].voices[0].events;

        // Two grace notes (A, B) followed by the four main notes.
        assert_eq!(events.len(), 6);
        let Event::Note(grace_a) = &events[0] else {
            panic!()
        };
        assert!(grace_a.grace);
        assert_eq!(grace_a.pitch.step, Step::A);
        let Event::Note(grace_b) = &events[1] else {
            panic!()
        };
        assert!(grace_b.grace);
        assert_eq!(grace_b.pitch.step, Step::B);
        let Event::Note(main) = &events[2] else {
            panic!()
        };
        assert!(!main.grace);
        assert_eq!(main.pitch.step, Step::C);

        let written = AbcFormat.write(&score).unwrap();
        let text = String::from_utf8(written.clone()).unwrap();
        assert!(text.contains('{') && text.contains('}'));

        let reread = AbcFormat.read(&written).unwrap();
        let reread_events = &reread.parts[0].measures[0].voices[0].events;
        assert_eq!(reread_events.len(), 6);
        let Event::Note(reread_grace_a) = &reread_events[0] else {
            panic!()
        };
        assert!(reread_grace_a.grace);
        assert_eq!(reread_grace_a.pitch.step, Step::A);
    }

    #[test]
    fn multiple_voices_round_trip_independently() {
        let text = "X:1\nT:Multi\nM:4/4\nL:1/8\n%%score (1 2)\nK:C\nV:1\nC2D2E2F2|]\nV:2\nC,2C,2C,2C,2|]\n";
        let score = AbcFormat.read(text.as_bytes()).unwrap();
        assert_eq!(score.parts.len(), 1);
        let part = &score.parts[0];
        assert_eq!(part.measures[0].voices.len(), 2);

        let voice1 = part.measures[0]
            .voices
            .iter()
            .find(|v| v.number == 1)
            .unwrap();
        let Event::Note(first) = &voice1.events[0] else {
            panic!()
        };
        assert_eq!(first.pitch.step, Step::C);
        assert_eq!(first.pitch.octave, 4);

        let voice2 = part.measures[0]
            .voices
            .iter()
            .find(|v| v.number == 2)
            .unwrap();
        let Event::Note(bass) = &voice2.events[0] else {
            panic!()
        };
        assert_eq!(bass.pitch.step, Step::C);
        assert_eq!(bass.pitch.octave, 3);

        let written = AbcFormat.write(&score).unwrap();
        let reread = AbcFormat.read(&written).unwrap();
        assert_eq!(reread.parts.len(), 1);
        assert_eq!(reread.parts[0].measures[0].voices.len(), 2);
        assert_eq!(reread.parts[0].measures, part.measures);

        // Without a `%%score` line, each voice is a part of its own.
        let separate = text.replace("%%score (1 2)\n", "");
        assert_eq!(AbcFormat.read(separate.as_bytes()).unwrap().parts.len(), 2);
    }

    fn note(step: Step) -> Note {
        Note::new(
            Pitch::new(step, 0, 4),
            Duration::new(NoteValue::Quarter),
            Tie::None,
        )
    }

    fn one_part(measures: Vec<Measure>) -> Score {
        let mut measures = measures;
        measures[0].attributes = MeasureAttributes {
            lower_clefs: Vec::new(),
            time_signature: Some(TimeSignature::default()),
            key_signature: Some(KeySignature::default()),
            clef: Some(Clef::Treble),
            tempo: None,
        };
        Score {
            pieces: Vec::new(),
            credits: Default::default(),
            title: Some("T".into()),
            composer: None,
            parts: vec![Part {
                capo: 0,
                tuning: Vec::new(),
                staves: 1,
                short_name: None,
                id: "P1".into(),
                name: Some("T".into()),
                measures,
                instrument: Default::default(),
            }],
        }
    }

    fn events(score: &Score, measure: usize) -> &[Event] {
        &score.parts[0].measures[measure].voices[0].events
    }

    fn assert_round_trips(score: &Score) {
        let written = AbcFormat.write(score).unwrap();
        let reread = AbcFormat.read(&written).unwrap();
        assert_eq!(
            reread.parts[0].measures,
            score.parts[0].measures,
            "written as:\n{}",
            String::from_utf8_lossy(&written)
        );
    }

    #[test]
    fn reads_dynamics_and_hairpins() {
        let text =
            "X:1\nT:Dyn\nM:4/4\nL:1/4\nK:C\n!p!C !<(!D !crescendo)!!f!E !>(!F|!>)!!sfz!G4|]\n";
        let score = AbcFormat.read(text.as_bytes()).unwrap();
        let notes: Vec<&Note> = (0..2)
            .flat_map(|m| events(&score, m))
            .map(|e| match e {
                Event::Note(n) => n,
                _ => panic!("expected notes"),
            })
            .collect();
        assert_eq!(notes[0].dynamic, Some(Dynamic::P));
        assert_eq!(notes[1].wedge, Some(Wedge::CrescendoStart));
        assert_eq!(notes[2].wedge, Some(Wedge::Stop));
        assert_eq!(notes[2].dynamic, Some(Dynamic::F));
        assert_eq!(notes[3].wedge, Some(Wedge::DiminuendoStart));
        assert_eq!(notes[4].wedge, Some(Wedge::Stop));
        assert_eq!(notes[4].dynamic, Some(Dynamic::Sfz));
        assert!(notes.iter().all(|n| n.articulations.is_empty()));
    }

    #[test]
    fn dynamics_and_hairpins_round_trip() {
        let mut notes: Vec<Note> = [Step::C, Step::D, Step::E, Step::F]
            .into_iter()
            .map(note)
            .collect();
        notes[0].dynamic = Some(Dynamic::Mp);
        notes[0].wedge = Some(Wedge::DiminuendoStart);
        notes[1].wedge = Some(Wedge::Stop);
        notes[1].dynamic = Some(Dynamic::Fp);
        notes[2].wedge = Some(Wedge::CrescendoStart);
        notes[3].wedge = Some(Wedge::Stop);
        notes[3].dynamic = Some(Dynamic::Ff);
        let mut measure = Measure::single_voice(
            1,
            MeasureAttributes::default(),
            notes.into_iter().map(Event::Note).collect(),
        );
        measure.barline.kind = BarlineType::LightHeavy;
        let score = one_part(vec![measure]);

        let text = String::from_utf8(AbcFormat.write(&score).unwrap()).unwrap();
        assert!(text.contains("!mp!") && text.contains("!>(!") && text.contains("!>)!"));
        assert!(text.contains("!<(!") && text.contains("!<)!"));
        assert_round_trips(&score);
    }

    #[test]
    fn articulations_ornaments_and_fermatas_round_trip() {
        let mut a = note(Step::C);
        a.articulations = vec![
            Articulation::Staccato,
            Articulation::Accent,
            Articulation::StrongAccent,
            Articulation::Tenuto,
            Articulation::Staccatissimo,
            Articulation::BreathMark,
            Articulation::Scoop,
            Articulation::Other("snap".into()),
        ];
        let mut b = note(Step::D);
        b.ornaments = vec![
            Ornament::TrillMark,
            Ornament::Mordent,
            Ornament::InvertedMordent,
            Ornament::Turn,
            Ornament::InvertedTurn,
            Ornament::WavyLine,
            Ornament::Tremolo(3),
            Ornament::Other("roll".into()),
        ];
        b.fermata = true;
        let mut rest = Rest::new(Duration::new(NoteValue::Quarter));
        rest.fermata = true;
        let mut chord = vec![note(Step::E), note(Step::G)];
        chord[0].articulations = vec![Articulation::Tenuto];
        chord[1].articulations = vec![Articulation::Tenuto];
        let mut measure = Measure::single_voice(
            1,
            MeasureAttributes::default(),
            vec![
                Event::Note(a),
                Event::Note(b),
                Event::Rest(rest),
                Event::Chord(chord),
            ],
        );
        measure.barline.kind = BarlineType::LightHeavy;
        assert_round_trips(&one_part(vec![measure]));
    }

    #[test]
    fn reads_named_decorations_and_decorations_inside_chords() {
        let text =
            "X:1\nT:Deco\nL:1/4\nK:C\n!tenuto!C !uppermordent!D !invertedfermata!z [!>!C.E]|]\n";
        let score = AbcFormat.read(text.as_bytes()).unwrap();
        let events = events(&score, 0);
        let Event::Note(c) = &events[0] else { panic!() };
        assert_eq!(c.articulations, vec![Articulation::Tenuto]);
        let Event::Note(d) = &events[1] else { panic!() };
        assert_eq!(d.ornaments, vec![Ornament::InvertedMordent]);
        let Event::Rest(z) = &events[2] else { panic!() };
        assert!(z.fermata);
        let Event::Chord(chord) = &events[3] else {
            panic!()
        };
        assert_eq!(chord[0].articulations, vec![Articulation::Accent]);
        assert_eq!(chord[1].articulations, vec![Articulation::Staccato]);
    }

    #[test]
    fn reads_chord_symbols_but_not_annotations() {
        let text = "X:1\nT:Chords\nL:1/4\nK:C\n\"Am7\"A \"^rit.\"B \"G/B\"z \"N.C.\"[CE] {c}\"F#m7b5\"D|]\n";
        let score = AbcFormat.read(text.as_bytes()).unwrap();
        let events = events(&score, 0);
        assert_eq!(events[0].chord_symbol(), ChordSymbol::parse("Am7").as_ref());
        assert_eq!(events[1].chord_symbol(), None);
        assert_eq!(events[2].chord_symbol(), ChordSymbol::parse("G/B").as_ref());
        assert_eq!(events[3].chord_symbol(), Some(&ChordSymbol::no_chord()));
        let Event::Chord(chord) = &events[3] else {
            panic!()
        };
        assert_eq!(chord[1].chord_symbol, None);
        // The grace note leaves the chord symbol for the main note.
        assert_eq!(events[4].chord_symbol(), None);
        assert_eq!(
            events[5].chord_symbol(),
            ChordSymbol::parse("F#m7b5").as_ref()
        );
    }

    #[test]
    fn chord_symbols_round_trip() {
        let mut first = Event::Note(note(Step::A));
        first.set_chord_symbol(ChordSymbol::parse("Bbmaj7/D"));
        let mut rest = Event::Rest(Rest::new(Duration::new(NoteValue::Quarter)));
        rest.set_chord_symbol(ChordSymbol::parse("Dsus4"));
        let mut chord = Event::Chord(vec![note(Step::C), note(Step::E)]);
        chord.set_chord_symbol(ChordSymbol::parse("C"));
        let mut grace = note(Step::B);
        grace.grace = true;
        let mut after_grace = Event::Note(note(Step::C));
        after_grace.set_chord_symbol(ChordSymbol::parse("G7b9"));
        let mut measure = Measure::single_voice(
            1,
            MeasureAttributes::default(),
            vec![first, rest, chord, Event::Note(grace), after_grace],
        );
        measure.barline.kind = BarlineType::LightHeavy;
        let score = one_part(vec![measure]);

        let text = String::from_utf8(AbcFormat.write(&score).unwrap()).unwrap();
        assert!(text.contains("\"Bbmaj7/D\"A") && text.contains("{B2}"));
        assert_round_trips(&score);
    }

    #[test]
    fn reads_barline_styles() {
        let text = "X:1\nT:Bars\nL:1/4\nK:C\nC4|D4||E4.|F4[|]G4[|A4|]\n";
        let score = AbcFormat.read(text.as_bytes()).unwrap();
        let kinds: Vec<BarlineType> = score.parts[0]
            .measures
            .iter()
            .map(|m| m.barline.kind)
            .collect();
        assert_eq!(
            kinds,
            vec![
                BarlineType::Regular,
                BarlineType::LightLight,
                BarlineType::Dotted,
                BarlineType::NoBarline,
                BarlineType::HeavyLight,
                BarlineType::LightHeavy,
            ]
        );
    }

    #[test]
    fn barline_styles_repeats_and_endings_round_trip() {
        let kinds = [
            BarlineType::Dotted,
            BarlineType::LightLight,
            BarlineType::HeavyLight,
            BarlineType::Regular,
            BarlineType::NoBarline,
            BarlineType::Regular,
            BarlineType::LightHeavy,
        ];
        let mut measures: Vec<Measure> = kinds
            .iter()
            .enumerate()
            .map(|(i, kind)| {
                let mut m = Measure::single_voice(
                    i as u32 + 1,
                    MeasureAttributes::default(),
                    vec![Event::Note(note(Step::C))],
                );
                m.barline.kind = *kind;
                m
            })
            .collect();
        measures[0].barline.repeat_start = true;
        measures[2].barline.repeat_start = true;
        measures[3].barline.ending = Some(Ending {
            numbers: vec![1, 2],
            measures: 1,
            closed: true,
        });
        measures[3].barline.repeat_end = Some(2);
        measures[4].barline.ending = Some(Ending {
            numbers: vec![3],
            measures: 1,
            closed: false,
        });
        let score = one_part(measures);

        let text = String::from_utf8(AbcFormat.write(&score).unwrap()).unwrap();
        assert!(text.contains("|:") && text.contains("[1,2") && text.contains(":|3"));
        assert!(text.contains(".|") && text.contains("[|]"));
        assert_round_trips(&score);
    }

    #[test]
    fn leading_repeat_and_ending_ranges() {
        let text = "X:1\nT:Lead\nL:1/4\nK:C\n|: C4 |1-2 D4 :|\n[3 E4 |]\n";
        let score = AbcFormat.read(text.as_bytes()).unwrap();
        let measures = &score.parts[0].measures;
        assert_eq!(measures.len(), 3);
        assert!(measures[0].barline.repeat_start);
        assert_eq!(
            measures[1].barline.ending.as_ref().unwrap().numbers,
            vec![1, 2]
        );
        assert_eq!(measures[1].barline.repeat_end, Some(2));
        assert_eq!(
            measures[2].barline.ending.as_ref().unwrap().numbers,
            vec![3]
        );
        assert_round_trips(&score);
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
        let mut measures: Vec<Measure> = marks
            .iter()
            .enumerate()
            .map(|(i, mark)| {
                let mut m = Measure::single_voice(
                    i as u32 + 1,
                    MeasureAttributes::default(),
                    vec![Event::Note(note(Step::D))],
                );
                m.navigation = vec![*mark];
                m
            })
            .collect();
        measures.last_mut().unwrap().barline.kind = BarlineType::LightHeavy;
        let score = one_part(measures);
        assert_round_trips(&score);

        let text = "X:1\nT:Nav\nL:1/4\nK:C\n!segno!C4|D4!D.S.alcoda!|!coda!E4 !fine!|]\n";
        let score = AbcFormat.read(text.as_bytes()).unwrap();
        let read: Vec<Vec<Navigation>> = score.parts[0]
            .measures
            .iter()
            .map(|m| m.navigation.clone())
            .collect();
        assert_eq!(
            read,
            vec![
                vec![Navigation::Segno],
                vec![Navigation::DalSegnoAlCoda],
                vec![Navigation::Coda, Navigation::Fine],
            ]
        );
    }

    #[test]
    fn several_navigation_marks_in_one_measure_round_trip() {
        let mut measures: Vec<Measure> = (1..=2)
            .map(|i| {
                Measure::single_voice(
                    i,
                    MeasureAttributes::default(),
                    vec![Event::Note(note(Step::E))],
                )
            })
            .collect();
        measures[0].navigation = vec![Navigation::Segno, Navigation::ToCoda];
        measures[1].navigation = vec![Navigation::Coda, Navigation::DalSegnoAlCoda];
        measures[1].barline.kind = BarlineType::LightHeavy;
        let score = one_part(measures);

        let text = String::from_utf8(AbcFormat.write(&score).unwrap()).unwrap();
        assert!(text.contains("S") && text.contains("!dacoda!"));
        assert_round_trips(&score);
    }

    #[test]
    fn ending_extents_are_inferred() {
        // 1st ending: two measures up to the `:|` (closed); 2nd ending: two
        // measures up to the `||` (open). In the second section, a
        // one-measure 1st ending closes at its own `:|`, and the 2nd ending
        // stops at the final `|]`.
        let text = "X:1\nT:Ext\nL:1/4\nK:C\n|: C4 |1 D4 | E4 :|2 F4 | G4 ||\n\
                    |: A4 |1 B4 :|2 c4 |]\n";
        let score = AbcFormat.read(text.as_bytes()).unwrap();
        let endings: Vec<Option<(Vec<u8>, u32, bool)>> = score.parts[0]
            .measures
            .iter()
            .map(|m| {
                m.barline
                    .ending
                    .as_ref()
                    .map(|e| (e.numbers.clone(), e.measures, e.closed))
            })
            .collect();
        assert_eq!(
            endings,
            vec![
                None,
                Some((vec![1], 2, true)),
                None,
                Some((vec![2], 2, false)),
                None,
                None,
                Some((vec![1], 1, true)),
                Some((vec![2], 1, false)),
            ]
        );
        assert_round_trips(&score);
    }

    #[test]
    fn an_unterminated_last_ending_covers_one_measure() {
        let text = "X:1\nT:Ext\nL:1/4\nK:C\n|: C4 |1 D4 :|2 E4 | F4 | G4\n";
        let score = AbcFormat.read(text.as_bytes()).unwrap();
        let ending = score.parts[0].measures[2].barline.ending.as_ref().unwrap();
        assert_eq!((ending.measures, ending.closed), (1, false));
    }

    fn read_losses(text: &str) -> (Score, LossReport) {
        let mut losses = LossReport::new();
        let score = AbcFormat
            .read_reporting(text.as_bytes(), &mut losses)
            .unwrap();
        (score, losses)
    }

    fn write_losses(score: &Score) -> (Vec<u8>, LossReport) {
        let mut losses = LossReport::new();
        let bytes = AbcFormat.write_reporting(score, &mut losses).unwrap();
        (bytes, losses)
    }

    #[test]
    fn a_simple_tune_loses_nothing_either_way() {
        let text = "X:1\nT:Simple\nC:Trad.\nM:3/4\nL:1/8\nK:G\n\
                    |: !p!G2 \"D7\"A2 .B2 | [GBd]4 {c}B2 :|\n";
        let (score, losses) = read_losses(text);
        assert!(losses.is_empty(), "{losses}");
        let (written, losses) = write_losses(&score);
        assert!(losses.is_empty(), "{losses}");
        let (_, losses) = read_losses(std::str::from_utf8(&written).unwrap());
        assert!(losses.is_empty(), "{losses}");
    }

    #[test]
    fn reads_and_writes_modes_meters_and_acciaccaturas() {
        let text = "X:1\nT:Modes\nM:C|\nL:1/8\nK:Ddor\n{/c}d4 e4 |\n";
        let score = AbcFormat.read(text.as_bytes()).unwrap();
        let measure = &score.parts[0].measures[0];
        let key = measure.attributes.key_signature.unwrap();
        assert_eq!((key.fifths, key.mode), (0, scores_core::Mode::Dorian));
        let time = measure.attributes.time_signature.unwrap();
        assert_eq!(
            (time.beats, time.beat_type, time.symbol),
            (2, 2, scores_core::TimeSymbol::Cut)
        );
        let Event::Note(grace) = &measure.voices[0].events[0] else {
            panic!("expected a grace note");
        };
        assert!(grace.grace && grace.grace_slash);

        let written = String::from_utf8(AbcFormat.write(&score).unwrap()).unwrap();
        assert!(written.contains("M:C|"), "{written}");
        assert!(written.contains("K:Ddor"), "{written}");
        assert!(written.contains("{/c}"), "{written}");

        let composite = AbcFormat
            .read(b"X:1\nT:Composite\nM:2+3/8\nL:1/8\nK:C\nCDEFG |\n")
            .unwrap();
        let time = composite.parts[0].measures[0]
            .attributes
            .time_signature
            .unwrap();
        assert_eq!((time.beats, time.beat_type), (5, 8));
        let written = String::from_utf8(AbcFormat.write(&composite).unwrap()).unwrap();
        assert!(written.contains("M:2+3/8"), "{written}");
    }

    #[test]
    fn restating_the_key_or_meter_is_no_change() {
        let (_, losses) = read_losses("X:1\nT:t\nM:4/4\nL:1/4\nK:D\nA4|[K:D][M:4/4] A4|]\n");
        assert!(losses.is_empty(), "{losses}");
    }

    #[test]
    fn reports_what_reading_drops() {
        let text = "X:1\nT:Lossy\nT:A subtitle\nT:Another\nR:reel\nM:4/4\nL:1/8\nQ:C=60\n\
                    K:Ddor octave=-1\n\
                    !p!z2 x2 \"Xyz\"c4 | Z2 |\nw: la la la\n\
                    W:words\ns:!f!\n{d}c6 C5 |\n";
        let (_, losses) = read_losses(text);
        assert_eq!(losses.get("subtitles"), 1, "{losses}");
        assert_eq!(losses.get("other information fields"), 1, "{losses}");
        assert_eq!(losses.get("tempo beats, read as quarters"), 1, "{losses}");
        assert_eq!(losses.get("voice octave shifts"), 1, "{losses}");
        assert_eq!(losses.get("dynamics on rests"), 1, "{losses}");
        assert_eq!(losses.get("invisible rests, made visible"), 1, "{losses}");
        assert_eq!(losses.get("unreadable chord symbols"), 1, "{losses}");
        assert_eq!(losses.get("lyrics without a note"), 2, "{losses}");
        assert_eq!(losses.get("words after the tune"), 1, "{losses}");
        assert_eq!(losses.get("symbol-line decorations"), 1, "{losses}");
        assert_eq!(losses.get("unusual durations, rounded"), 1, "{losses}");
    }

    #[test]
    fn reports_what_writing_drops() {
        let mut first = note(Step::C);
        first.articulations.push(Articulation::Doit);
        first.dynamic = Some(Dynamic::Other("dolce".into()));
        first.technical.push(Technical::Harmonic);
        first.spanners.push(Spanner::start(SpannerKind::Line {
            style: scores_core::LineStyle::Dashed,
            text: None,
        }));
        first.tab = Some(scores_core::TabPosition { string: 1, fret: 3 });
        let mut second = note(Step::D);
        second.notehead = scores_core::Notehead::Cross;
        second.cue = true;
        let mut score = one_part(vec![Measure::single_voice(
            1,
            MeasureAttributes::default(),
            vec![Event::Note(first), Event::Note(second)],
        )]);
        score.parts[0].measures[0].attributes.clef = Some(Clef::Tab);
        score.parts[0].tuning = vec![Pitch::new(Step::E, 0, 4)];

        let (_, losses) = write_losses(&score);
        assert_eq!(losses.get("noteheads"), 1, "{losses}");
        assert_eq!(losses.get("cue notes"), 1, "{losses}");
        assert_eq!(losses.get("harmonics"), 1, "{losses}");
        assert_eq!(losses.get("lines between notes"), 1, "{losses}");
        assert_eq!(losses.get("tablature clefs"), 1, "{losses}");
        assert_eq!(losses.get("string tunings and capos"), 1, "{losses}");
        assert_eq!(losses.get("tablature strings and frets"), 1, "{losses}");
        assert_eq!(
            losses.get("articulations without an ABC decoration"),
            1,
            "{losses}"
        );
        assert_eq!(
            losses.get("dynamics without an ABC decoration"),
            1,
            "{losses}"
        );
    }

    #[test]
    fn credits_and_tunes_round_trip_as_header_and_pieces() {
        let text = "%%abc-copyright (c) 2026 Someone\n\nX:1\nT:Song\nT:A subtitle\n\
                    C:Composer\nC:Words: Poet\nC:arr. Arranger\nM:4/4\nL:1/4\nK:C\nCDEF|]\n\n\
                    X:2\nT:Second\nM:3/4\nL:1/4\nK:G\nGAB|]\n";
        let (score, losses) = read_losses(text);
        assert!(losses.is_empty(), "{losses}");
        assert_eq!(score.title.as_deref(), Some("Song"));
        assert_eq!(score.composer.as_deref(), Some("Composer"));
        let credits = &score.credits;
        assert_eq!(credits.subtitle.as_deref(), Some("A subtitle"));
        assert_eq!(credits.lyricist.as_deref(), Some("Poet"));
        assert_eq!(credits.arranger.as_deref(), Some("Arranger"));
        assert_eq!(credits.copyright.as_deref(), Some("(c) 2026 Someone"));
        assert_eq!(score.parts.len(), 1);
        assert_eq!(score.pieces.len(), 1);
        assert_eq!(score.pieces[0].title.as_deref(), Some("Second"));
        assert_eq!(
            score.pieces[0].parts[0].measures[0].voices[0].events.len(),
            3
        );

        let (written, losses) = write_losses(&score);
        assert!(losses.is_empty(), "{losses}");
        let text = String::from_utf8(written).unwrap();
        assert!(text.contains("|]\n\nX:2\nT:Second\n"), "{text}");
        assert_eq!(AbcFormat.read(text.as_bytes()).unwrap(), score);
    }

    #[test]
    fn lyrics_are_read_from_w_lines() {
        let text = "X:1\nT:t\nM:4/4\nL:1/4\nK:C\nC D E z|F G2 A|\n\
                    w:1.~Hel-lo world | wide_ a\nw:Two * - | \\-x\n";
        let score = AbcFormat.read(text.as_bytes()).unwrap();
        let lyrics: Vec<Vec<Lyric>> = score.parts[0]
            .measures
            .iter()
            .flat_map(|m| &m.voices[0].events)
            .filter_map(|e| e.notes().first())
            .map(|n| n.lyrics.clone())
            .collect();
        let mut hel = Lyric::new(1, "Hel");
        hel.syllabic = Syllabic::Begin;
        hel.label = Some("1.".into());
        let mut lo = Lyric::new(1, "lo");
        lo.syllabic = Syllabic::End;
        let mut wide = Lyric::new(1, "wide");
        wide.extend = true;
        assert_eq!(lyrics[0], vec![hel, Lyric::new(2, "Two")]);
        assert_eq!(lyrics[1], vec![lo]);
        assert_eq!(lyrics[2], vec![Lyric::new(1, "world")]);
        // `|` moves on to the next bar's first note; `-` alone skips notes.
        assert_eq!(lyrics[3], vec![wide, Lyric::new(2, "-x")]);
        assert_eq!(lyrics[4], vec![]);
        assert_eq!(lyrics[5], vec![Lyric::new(1, "a")]);
    }

    #[test]
    fn lyrics_round_trip() {
        let mut notes: Vec<Note> = [Step::C, Step::D, Step::E, Step::F]
            .into_iter()
            .map(note)
            .collect();
        notes[0].lyrics = vec![Lyric::new(1, "sing"), Lyric::new(2, "two words")];
        notes[0].lyrics[0].syllabic = Syllabic::Begin;
        notes[0].lyrics[0].label = Some("1.".into());
        notes[1].lyrics = vec![Lyric::new(1, "ing")];
        notes[1].lyrics[0].syllabic = Syllabic::End;
        notes[1].lyrics[0].extend = true;
        notes[3].lyrics = vec![Lyric::new(1, "x-ray"), Lyric::new(2, "end")];
        let mut score = one_part(vec![
            Measure::single_voice(
                1,
                MeasureAttributes::default(),
                notes.drain(..2).map(Event::Note).collect(),
            ),
            Measure::single_voice(
                2,
                MeasureAttributes::default(),
                notes.into_iter().map(Event::Note).collect(),
            ),
        ]);
        score.parts[0].measures[1].barline.kind = BarlineType::LightHeavy;
        let (written, losses) = write_losses(&score);
        assert!(losses.is_empty(), "{losses}");
        let text = String::from_utf8(written).unwrap();
        assert!(text.contains("\nw:1.~sing-ing | _ x\\-ray |\n"), "{text}");
        assert_round_trips(&score);
    }

    #[test]
    fn directions_rehearsal_marks_and_slurs_round_trip() {
        let text = "X:1\nT:t\nM:4/4\nL:1/4\nK:C\n[P:A] \"^dolce\"(C D) .(E \"_sotto voce\"F)|\
                    [P:B] G4 \"^rit.\"|]\n";
        let score = AbcFormat.read(text.as_bytes()).unwrap();
        let measures = &score.parts[0].measures;
        assert_eq!(measures[0].rehearsal_mark.as_deref(), Some("A"));
        assert_eq!(measures[1].rehearsal_mark.as_deref(), Some("B"));
        let directions: Vec<(f64, &str, scores_core::Placement)> = measures
            .iter()
            .flat_map(|m| &m.directions)
            .map(|d| (d.position, d.text.as_str(), d.placement))
            .collect();
        use scores_core::Placement::{Above, Below};
        assert_eq!(
            directions,
            vec![
                (0.0, "dolce", Above),
                (3.0, "sotto voce", Below),
                (4.0, "rit.", Above)
            ]
        );
        let slurs: Vec<(scores_core::Slur, scores_core::LineStyle)> = events(&score, 0)
            .iter()
            .map(|e| (e.notes()[0].slur, e.notes()[0].slur_style))
            .collect();
        use scores_core::{LineStyle, Slur};
        assert_eq!(
            slurs,
            vec![
                (Slur::Start, LineStyle::Solid),
                (Slur::Stop, LineStyle::Solid),
                (Slur::Start, LineStyle::Dotted),
                (Slur::Stop, LineStyle::Solid),
            ]
        );
        let (_, losses) = write_losses(&score);
        assert!(losses.is_empty(), "{losses}");
        assert_round_trips(&score);
    }

    #[test]
    fn technical_marks_arpeggios_and_lines_round_trip() {
        let text = "X:1\nT:t\nM:4/4\nL:1/4\nK:C\n\
                    u!3!C v!open!D !8va(!!ped!E !plus!!thumb!F|\
                    !arpeggio![CEG] !-(!A !8va)!!-)!B !ped-up!!~(!c !~)!d|]\n";
        let score = AbcFormat.read(text.as_bytes()).unwrap();
        let first = |m: usize, i: usize| events(&score, m)[i].notes()[0].clone();
        assert_eq!(
            first(0, 0).technical,
            vec![Technical::UpBow, Technical::Fingering(3)]
        );
        assert_eq!(
            first(0, 1).technical,
            vec![Technical::DownBow, Technical::OpenString]
        );
        assert_eq!(
            first(0, 2).spanners,
            vec![
                Spanner::start(SpannerKind::Ottava(1)),
                Spanner::start(SpannerKind::Pedal { line: false })
            ]
        );
        assert_eq!(
            first(0, 3).technical,
            vec![Technical::Stopped, Technical::Fingering(0)]
        );
        assert_eq!(first(1, 0).arpeggio, Some(scores_core::Arpeggio::Plain));
        assert_eq!(
            first(1, 1).spanners,
            vec![Spanner::start(SpannerKind::Glissando { wavy: false })]
        );
        assert_eq!(
            first(1, 3).spanners,
            vec![
                Spanner::stop(SpannerKind::Pedal { line: false }),
                Spanner::start(SpannerKind::Glissando { wavy: true })
            ]
        );
        let (_, losses) = write_losses(&score);
        assert!(losses.is_empty(), "{losses}");
        assert_round_trips(&score);
    }

    #[test]
    fn a_score_directive_makes_grand_staves() {
        let text = "X:1\nT:Piano\nM:4/4\nL:1/4\n%%score {(RH1 RH2) LH} Fl\n\
                    V:RH1 name=\"Piano\" snm=\"Pno.\"\nV:RH2\nV:LH clef=bass\nV:Fl name=Flute\nK:C\n\
                    [V:RH1] c4|e4|]\n[V:RH2] E4|G4|]\n[V:LH] C,2 [K:clef=treble] C2|[K:clef=bass] C,4|]\n\
                    [V:Fl] g4|a4|]\n";
        let (score, losses) = read_losses(text);
        assert!(losses.is_empty(), "{losses}");
        assert_eq!(score.parts.len(), 2);
        let piano = &score.parts[0];
        assert_eq!(piano.name.as_deref(), Some("Piano"));
        assert_eq!(piano.short_name.as_deref(), Some("Pno."));
        assert_eq!(piano.staves, 2);
        let first = &piano.measures[0];
        let voices: Vec<(u8, u8)> = first.voices.iter().map(|v| (v.number, v.staff)).collect();
        assert_eq!(voices, vec![(1, 0), (2, 0), (3, 1)]);
        assert_eq!(first.attributes.clef_of(1), Some(Clef::Bass));
        assert_eq!(
            first.clef_changes,
            vec![scores_core::ClefChange {
                position: 2.0,
                clef: Clef::Treble,
                staff: 1
            }]
        );
        assert_eq!(piano.measures[1].attributes.clef_of(1), Some(Clef::Bass));
        assert_eq!(score.parts[1].name.as_deref(), Some("Flute"));

        let (written, losses) = write_losses(&score);
        assert!(losses.is_empty(), "{losses}");
        let text = String::from_utf8(written).unwrap();
        assert!(text.contains("%%score {(1 2) 3} 4\n"), "{text}");
        assert_eq!(AbcFormat.read(text.as_bytes()).unwrap(), score);
    }

    #[test]
    fn multi_measure_rests_fill_their_measures_and_tuplets_follow_the_meter() {
        let score = read_body("K:C", "Z3 :| (5C/D/E/F/G/ z3 |]");
        let measures = &score.parts[0].measures;
        assert_eq!(measures.len(), 4);
        for measure in &measures[..3] {
            let rests: Vec<Duration> = measure.voices[0]
                .events
                .iter()
                .map(Event::duration)
                .collect();
            assert_eq!(rests, vec![Duration::new(NoteValue::Whole)]);
        }
        assert_eq!(measures[2].barline.repeat_end, Some(2));
        let tuplet = events(&score, 3)[0].duration().tuplet.unwrap();
        assert_eq!((tuplet.actual, tuplet.normal), (5, 2));
    }

    #[test]
    fn changes_inside_the_tune_round_trip() {
        let text = "X:1\nT:t\nM:4/4\nL:1/4\nQ:3/8=60\nK:C clef=alto\n\
                    C4|[K:D][M:3/4][Q:1/4=120] F3|[L:1/8][K:clef=treble-8] F6|]\n";
        let (score, losses) = read_losses(text);
        assert!(losses.is_empty(), "{losses}");
        let measures = &score.parts[0].measures;
        let first = &measures[0].attributes;
        assert_eq!(first.tempo, Some(scores_core::Tempo { bpm: 90.0 }));
        assert_eq!(first.clef, Some(Clef::Alto));
        let second = &measures[1].attributes;
        assert_eq!(second.key_signature.unwrap().fifths, 2);
        assert_eq!(second.time_signature, Some(TimeSignature::new(3, 4)));
        assert_eq!(second.tempo, Some(scores_core::Tempo { bpm: 120.0 }));
        assert_eq!(measures[2].attributes.clef, Some(Clef::TrebleOctaveDown));
        let Event::Note(f) = &events(&score, 2)[0] else {
            panic!()
        };
        assert_eq!(f.duration, Duration::dotted(NoteValue::Half, 1));
        assert_eq!(f.pitch.alter, 1);

        let (_, losses) = write_losses(&score);
        assert!(losses.is_empty(), "{losses}");
        assert_round_trips(&score);
    }
}
