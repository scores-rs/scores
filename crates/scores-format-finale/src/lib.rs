//! Finale plugin: reads `.musx` files (Finale 2014 and later), and the
//! EnigmaXML inside them as extracted by `denigma` (`.enigmaxml`). Read-only -
//! Finale was discontinued in 2024, so there's nothing to write files for.
//!
//! The format itself - the `.musx` container and EnigmaXML's records - is
//! decoded by the [`finale_scores`] crate; this plugin only turns those
//! records into a [`Score`]: it lays out the entries as measures and voices,
//! spells pitches, and recognizes markings from the glyphs Finale draws
//! them with. Both follow Robert Patterson's MIT-licensed `musxdom` and
//! `denigma` projects, which reverse-engineered the format.
//!
//! This is an early reader. What it covers:
//! - Staves in score order (Scroll View's staff list), named from their
//!   full and abbreviated names with Enigma text formatting stripped, plus
//!   the title, subtitle, composer, lyricist, arranger and copyright from
//!   the file info.
//! - Stem directions fixed in the score, and beams as Finale stores them
//!   (notes shorter than a quarter beamed until an entry marked as a beam
//!   start, a rest or a longer note).
//! - Tablature staves: the tab clef, the fretted instrument's strings
//!   (assumed listed from string 1, the highest) and capo. Notes' strings
//!   and frets aren't read (reported).
//! - Instruments on several staves (a piano, an organ) as one part on
//!   that many staves: Finale's multi-staff instrument groups, or in files
//!   without any, the staves a piano brace joins. Notes crossed to another
//!   staff of their instrument are cross-staff notes; slurs and hairpins
//!   from one staff to another are still lost.
//! - Lyrics: each entry's verse, chorus and section syllables (read as
//!   the verse of their number), split from their text the way Finale
//!   counts syllables, with hyphens and word extensions.
//! - Text expressions other than dynamics, tempo and navigation marks as
//!   text directions at their position; expressions in the rehearsal-mark
//!   category as rehearsal marks (automatic ones numbered in their
//!   style).
//! - Notes, chords and rests with their pitch, duration (dots included)
//!   and ties, from all four layers. A layer's voice 2 entries become a
//!   separate voice (layer `n` is voices `2n - 1` and `2n`). Grace notes,
//!   slashed or not. Every value from maxima to 256th.
//! - Tuplets, including nested ones (multiplied into a single ratio).
//! - Time signatures (including compound ones, abbreviated C/¢ ones and
//!   composite numerators such as 2+2+3/8), linear key signatures
//!   (major/minor; other modes read as major), including staves'
//!   independent key/time signatures.
//! - Clefs, at a measure's start and partway through it, read from the
//!   file's own clef table (each clef's character and where it puts middle
//!   C), or Finale's default table if the file has none.
//! - Entries starting at or past the barline are dropped: they're how
//!   beams across barlines are faked, and Finale doesn't play overfill.
//! - Key-signature transposition (`<keysig>`): Finale stores concert
//!   pitch, the model written pitch, so notes and keys are transposed -
//!   including Finale's enharmonic simplification of written keys with 7 or
//!   more accidentals, unless the staff turns it off (then keys beyond 7
//!   sharps/flats are kept as they are).
//! - Barline style and repeat barlines (the repeat count is always 2).
//! - Articulations, ornaments and fermatas (`articAssign`), recognized from
//!   their symbol in SMuFL fonts (Finale 27's Finale Maestro, Bravura, ...)
//!   or the legacy Maestro font: accents, staccato and its variants, tenuto,
//!   stress marks, breath marks, caesuras, trills, turns (vertical ones
//!   included), mordents, Schleifers, tremolo strokes, jazz
//!   scoops/doits/falls, bowings, harmonics, open and stopped marks,
//!   fingerings and pedal signs; arpeggios and trill extensions (Finale's
//!   "copy" articulations) by their glyph. A chord's marks go on its first
//!   note, a rest only keeps a fermata. Hidden marks, shape-drawn ones, and
//!   symbols in other fonts are skipped.
//! - Dynamics, from text expressions whose glyphs or words spell one
//!   (music-font glyphs anywhere in the text, words like "forte" only as
//!   the whole text), placed on the note at the expression's position or
//!   the next one in that measure (dropped if only rests follow).
//!   Part-only and hidden expressions aren't read.
//! - Tempo and navigation marks from text expressions, for the whole score
//!   whichever staff they're on: a metronome mark ("♩ = 120", "Allegro
//!   (q. = c. 80)", the note in a music or text font) as the measure's
//!   tempo in quarters per minute (a measure keeps its first; words around
//!   it are dropped), and segno/coda glyphs or texts such as "D.S. al
//!   Coda", "Fine" and "To Coda" as the measure's navigation marks.
//! - Slurs and hairpins (smart shapes), entry-attached or beat-attached.
//!   Following musxdom, slurs that stand in for ties are recognized: one
//!   from an entry to itself (an l.v. or tie end) is dropped, and a level
//!   beat-attached slur from a lone note into a later chord holding its
//!   pitch (an "arpeggiated tie") becomes a tie. Backwards shapes are
//!   invalid in Finale and skipped. A note carries one hairpin marker, so
//!   a hairpin starting where another ends replaces that one's stop.
//!   Dashed slurs are read as dashed. Trill smart shapes become a trill
//!   mark and wavy line (a trill extension just the wavy line) on the note
//!   they start at. Octave lines become ottavas, glissandos and tab slides
//!   glissandos, dashed, solid and custom lines lines between notes.
//!
//! Not read yet:
//! - Chromatic ("other") staff transposition and staff styles.
//! - Nonlinear (custom) keys: they read as C major.
//! - Composite time signatures with mixed beat units (3/8+2/4).
//! - Church modes, and cue notes (Finale has no cue flag of its own).
//! - Instruments' MIDI programs, chord symbols, endings and text repeats
//!   (Finale's own D.C./D.S. objects, as opposed to expressions). Tempo
//!   comes only from metronome marks, not playback data. Shape
//!   expressions (graphic dynamics), noteheads, bends, and slurs, hairpins
//!   or lines between staves.
//! - Linked parts: only the score is read.
//! - Legacy `.mus` files (an unrelated binary format).
//!
//! What the reader sees but drops or approximates (unrecognized
//! articulations, smart shapes it doesn't read, approximated keys and
//! meters) is reported through [`FormatReader::read_reporting`].

mod convert;
mod markings;
mod read;

use scores_core::{Format, FormatReader, FormatWriter, LossReport, Result, Score, ScoresError};

pub struct FinaleFormat;

impl FormatReader for FinaleFormat {
    fn read_reporting(&self, data: &[u8], losses: &mut LossReport) -> Result<Score> {
        read::read(data, losses)
    }
}

impl FormatWriter for FinaleFormat {
    fn can_write(&self) -> bool {
        false
    }

    fn write_reporting(&self, _score: &Score, _losses: &mut LossReport) -> Result<Vec<u8>> {
        Err(ScoresError::Unsupported(
            "writing Finale files (the format is read-only)".into(),
        ))
    }
}

impl Format for FinaleFormat {
    fn id(&self) -> &'static str {
        "finale"
    }

    fn name(&self) -> &'static str {
        "Finale"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["musx", "enigmaxml"]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use scores_core::{
        Articulation, Clef, Dynamic, Event, Navigation, NoteValue, Ornament, Pitch, Slur, Step,
        Tie, TimeSignature, Transposition, Tuplet, Wedge,
    };

    fn musx(enigma: &str) -> Vec<u8> {
        finale_scores::container::pack(enigma).unwrap()
    }

    /// One staff, two measures: a C major quarter-note line with a chord and
    /// a tie into a triplet, then an empty measure in E-flat. The first
    /// measure is marked up: a staccato and a slur from the first note to
    /// the third, a crescendo over the first half, mf on the chord and a
    /// fermata in the triplet - plus a hidden staccato, a part-only mf and
    /// an l.v. slur (one entry to itself), none of which belong in the score.
    fn document(staff_extra: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<finale version="27.4" xmlns="http://www.makemusic.com/2012/finale">
  <others>
    <frameSpec cmper="1" inci="0"><startEntry>1</startEntry><endEntry>7</endEntry></frameSpec>
    <instUsed cmper="0" inci="0"><inst>1</inst></instUsed>
    <instUsed cmper="65400" inci="0"><inst>32767</inst></instUsed>
    <measSpec cmper="1"><beats>4</beats><divbeat>1024</divbeat><barline>normal</barline></measSpec>
    <measSpec cmper="2"><beats>2</beats><divbeat>1536</divbeat><keySig><key>253</key></keySig><barline>final</barline><bacRepBar/></measSpec>
    <staffSpec cmper="1"><fullName>2</fullName>{staff_extra}</staffSpec>
    <staffSpec cmper="32767"><hideClefs/></staffSpec>
    <textBlock cmper="2"><textID>5</textID></textBlock>
    <fontName cmper="0"><name>Finale Maestro</name></fontName>
    <articDef cmper="1"><charMain>58530</charMain></articDef>
    <articDef cmper="2"><charMain>58560</charMain></articDef>
    <measExprAssign cmper="1" inci="0"><textExprID>1</textExprID><horzEduOff>1024</horzEduOff><staffAssign>1</staffAssign></measExprAssign>
    <measExprAssign cmper="1" inci="1"><textExprID>1</textExprID><staffAssign>1</staffAssign><showStaffList>partOnly</showStaffList></measExprAssign>
    <textExprDef cmper="1"><textIDKey>1</textIDKey></textExprDef>
    <smartShape cmper="1"><shapeType>slurAuto</shapeType><entryBased/>
      <startTermSeg><endPt><inst>1</inst><meas>1</meas><entryNum>1</entryNum></endPt></startTermSeg>
      <endTermSeg><endPt><inst>1</inst><meas>1</meas><entryNum>3</entryNum></endPt></endTermSeg></smartShape>
    <smartShape cmper="2"><shapeType>cresc</shapeType>
      <startTermSeg><endPt><inst>1</inst><meas>1</meas></endPt></startTermSeg>
      <endTermSeg><endPt><inst>1</inst><meas>1</meas><edu>2048</edu></endPt></endTermSeg></smartShape>
    <smartShape cmper="3"><shapeType>slurAuto</shapeType><entryBased/>
      <startTermSeg><endPt><inst>1</inst><meas>1</meas><entryNum>7</entryNum></endPt></startTermSeg>
      <endTermSeg><endPt><inst>1</inst><meas>1</meas><entryNum>7</entryNum></endPt></endTermSeg></smartShape>
  </others>
  <details>
    <gfhold cmper1="1" cmper2="1"><clefID>3</clefID><frame1>1</frame1></gfhold>
    <gfhold cmper1="1" cmper2="1" part="1" shared="false"><clefID>0</clefID><frame1>1</frame1></gfhold>
    <articAssign entnum="1" inci="0"><articDef>1</articDef></articAssign>
    <articAssign entnum="6" inci="0"><articDef>2</articDef></articAssign>
    <articAssign entnum="7" inci="0"><articDef>1</articDef><hide/></articAssign>
    <tupletDef entnum="5" inci="0"><symbolicNum>3</symbolicNum><symbolicDur>512</symbolicDur><refNum>2</refNum><refDur>512</refDur></tupletDef>
  </details>
  <entries>
    <entry entnum="1" prev="0" next="2"><dura>1024</dura><numNotes>1</numNotes><isValid/><isNote/>
      <note id="1"><harmLev>0</harmLev><harmAlt>0</harmAlt><isValid/></note></entry>
    <entry entnum="2" prev="1" next="3"><dura>1024</dura><numNotes>2</numNotes><isValid/><isNote/>
      <note id="1"><harmLev>2</harmLev><harmAlt>0</harmAlt><isValid/></note>
      <note id="2"><harmLev>4</harmLev><harmAlt>1</harmAlt><isValid/><tieStart/></note></entry>
    <entry entnum="3" prev="2" next="5"><dura>1024</dura><numNotes>1</numNotes><isValid/><isNote/>
      <note id="1"><harmLev>4</harmLev><harmAlt>1</harmAlt><isValid/><tieEnd/></note></entry>
    <entry entnum="5" prev="3" next="6"><dura>512</dura><numNotes>0</numNotes><isValid/><tupletStart/></entry>
    <entry entnum="6" prev="5" next="7"><dura>512</dura><numNotes>1</numNotes><isValid/><isNote/>
      <note id="1"><harmLev>-1</harmLev><harmAlt>0</harmAlt><isValid/></note></entry>
    <entry entnum="7" prev="6" next="0"><dura>512</dura><numNotes>1</numNotes><isValid/><isNote/>
      <note id="1"><harmLev>-7</harmLev><harmAlt>0</harmAlt><isValid/></note></entry>
  </entries>
  <texts>
    <expression number="1">^fontMus(Font0,0)^size(24)^nfx(0)&#xE52D;</expression>
    <fileInfo type="title">Test &amp; Song</fileInfo>
    <fileInfo type="composer">Someone</fileInfo>
    <blockText number="5">^fontid(1)^size(14)^nfx(0)Clarinet in B^flat()</blockText>
  </texts>
</finale>"#
        )
    }

    #[test]
    fn reads_a_minimal_score() {
        let score = FinaleFormat.read(&musx(&document(""))).unwrap();
        assert_eq!(score.title.as_deref(), Some("Test & Song"));
        assert_eq!(score.composer.as_deref(), Some("Someone"));
        // The hidden scratch staff 32767 isn't in the score's staff list.
        assert_eq!(score.parts.len(), 1);
        let part = &score.parts[0];
        assert_eq!(part.name.as_deref(), Some("Clarinet in B♭"));
        assert_eq!(part.measures.len(), 2);

        let first = &part.measures[0];
        assert_eq!(
            first.attributes.time_signature,
            Some(TimeSignature::default())
        );
        // The score's clef (bass), not linked part 1's (treble).
        assert_eq!(first.attributes.clef, Some(Clef::Bass));
        let events = &first.voices[0].events;
        assert_eq!(events.len(), 6);
        let Event::Note(c) = &events[0] else {
            panic!("expected a note")
        };
        assert_eq!(c.pitch, Pitch::new(Step::C, 0, 4));
        assert_eq!(c.duration.base, NoteValue::Quarter);
        let Event::Chord(chord) = &events[1] else {
            panic!("expected a chord")
        };
        assert_eq!(chord[0].pitch, Pitch::new(Step::E, 0, 4));
        assert_eq!(chord[1].pitch, Pitch::new(Step::G, 1, 4));
        assert_eq!(chord[1].tie, Tie::Start);
        let Event::Note(tied) = &events[2] else {
            panic!("expected a note")
        };
        assert_eq!(tied.tie, Tie::Stop);

        let triplet = Some(Tuplet {
            actual: 3,
            normal: 2,
        });
        for event in &events[3..] {
            assert_eq!(event.duration().tuplet, triplet);
        }
        assert!(matches!(events[3], Event::Rest(_)));
        let Event::Note(low) = &events[5] else {
            panic!("expected a note")
        };
        assert_eq!(low.pitch, Pitch::new(Step::C, 0, 3));

        let second = &part.measures[1];
        let six_eight = TimeSignature::new(6, 8);
        assert_eq!(second.attributes.time_signature, Some(six_eight));
        assert_eq!(second.attributes.key_signature.map(|k| k.fifths), Some(-3));
        assert_eq!(second.attributes.clef, None);
        assert_eq!(second.barline.repeat_end, Some(2));
        // No music for the staff: a dotted-half rest fills the measure.
        let Event::Rest(rest) = &second.voices[0].events[0] else {
            panic!("expected a rest")
        };
        assert_eq!(rest.duration.base, NoteValue::Half);
        assert_eq!(rest.duration.dots, 1);
    }

    #[test]
    fn reads_markings() {
        let score = FinaleFormat.read(&musx(&document(""))).unwrap();
        let events = &score.parts[0].measures[0].voices[0].events;
        let note = |i: usize| match &events[i] {
            Event::Note(n) => n.clone(),
            Event::Chord(notes) => notes[0].clone(),
            Event::Rest(_) => panic!("expected a note at {i}"),
        };
        let first = note(0);
        assert_eq!(first.articulations, vec![Articulation::Staccato]);
        assert_eq!(first.slur, Slur::Start);
        assert_eq!(first.wedge, Some(Wedge::CrescendoStart));
        assert_eq!(first.dynamic, None);
        assert_eq!(note(1).dynamic, Some(Dynamic::Mf));
        assert_eq!(note(2).slur, Slur::Stop);
        assert_eq!(note(2).wedge, Some(Wedge::Stop));
        assert!(note(4).fermata);
        let last = note(5);
        assert!(last.articulations.is_empty());
        assert_eq!(last.slur, Slur::None);
    }

    /// A tempo mark and a segno in measure 1 (on the top staff, as Finale
    /// assigns score-wide marks), "D.S. al Coda" in measure 2, a trill from
    /// the first note and a wavy line from the triplet's first note.
    fn with_directions() -> String {
        document("")
            .replace(
                "  </others>",
                r#"    <measExprAssign cmper="1" inci="2"><textExprID>2</textExprID><staffAssign>-1</staffAssign></measExprAssign>
    <measExprAssign cmper="1" inci="3"><textExprID>3</textExprID><staffAssign>-1</staffAssign></measExprAssign>
    <measExprAssign cmper="2" inci="0"><textExprID>4</textExprID><staffAssign>-1</staffAssign><horzEduOff>2048</horzEduOff></measExprAssign>
    <textExprDef cmper="2"><textIDKey>2</textIDKey></textExprDef>
    <textExprDef cmper="3"><textIDKey>3</textIDKey></textExprDef>
    <textExprDef cmper="4"><textIDKey>4</textIDKey></textExprDef>
    <smartShape cmper="4"><shapeType>trill</shapeType><entryBased/>
      <startTermSeg><endPt><inst>1</inst><meas>1</meas><entryNum>1</entryNum></endPt></startTermSeg>
      <endTermSeg><endPt><inst>1</inst><meas>1</meas><entryNum>2</entryNum></endPt></endTermSeg></smartShape>
    <smartShape cmper="5"><shapeType>trillExt</shapeType>
      <startTermSeg><endPt><inst>1</inst><meas>1</meas><edu>3412</edu></endPt></startTermSeg>
      <endTermSeg><endPt><inst>1</inst><meas>1</meas><edu>4000</edu></endPt></endTermSeg></smartShape>
  </others>"#,
            )
            .replace(
                "  </texts>",
                r#"    <expression number="2">^fontTxt(Times,4096)^size(12)^nfx(1)Allegro (^fontMus(Font0,0)&#xECA5;&#xECB7;^fontTxt(Times,4096) = c. 80)</expression>
    <expression number="3">^fontMus(Font0,0)^size(24)^nfx(0)&#xE047;</expression>
    <expression number="4">^fontTxt(Times,4096)^size(12)^nfx(2)D.S. al Coda</expression>
  </texts>"#,
            )
    }

    #[test]
    fn reads_tempo_navigation_and_trills() {
        let mut losses = LossReport::new();
        let score = FinaleFormat
            .read_reporting(&musx(&with_directions()), &mut losses)
            .unwrap();
        let measures = &score.parts[0].measures;
        // A dotted quarter at 80 is 120 quarters a minute.
        assert_eq!(measures[0].attributes.tempo.map(|t| t.bpm), Some(120.0));
        assert_eq!(measures[0].navigation, vec![Navigation::Segno]);
        assert_eq!(measures[1].attributes.tempo, None);
        assert_eq!(measures[1].navigation, vec![Navigation::DalSegnoAlCoda]);
        let ornaments = |i: usize| match &measures[0].voices[0].events[i] {
            Event::Note(n) => n.ornaments.clone(),
            Event::Chord(notes) => notes[0].ornaments.clone(),
            Event::Rest(_) => panic!("expected a note at {i}"),
        };
        assert_eq!(ornaments(0), [Ornament::TrillMark, Ornament::WavyLine]);
        assert_eq!(ornaments(4), [Ornament::WavyLine]);
        // "Allegro" has no place in the model; the rest is read.
        assert_eq!(losses.get("tempo texts"), 1, "{losses}");
        assert_eq!(losses.get("text directions"), 0, "{losses}");
        assert_eq!(losses.get("trill lines"), 0, "{losses}");
    }

    #[test]
    fn reads_clef_changes_symbols_and_dashed_slurs() {
        let enigma = document("")
            .replace(
                r#"<measSpec cmper="1"><beats>4</beats><divbeat>1024</divbeat>"#,
                r#"<measSpec cmper="1"><beats>4</beats><divbeat>1024</divbeat><abbrvTime/>"#,
            )
            .replace(
                r#"<gfhold cmper1="1" cmper2="1"><clefID>3</clefID>"#,
                r#"<gfhold cmper1="1" cmper2="1"><clefListID>9</clefListID>"#,
            )
            .replace(
                "  <others>",
                r#"  <options><clefOptions>
    <clefDef index="0"><adjust>-10</adjust><clefChar>57424</clefChar></clefDef>
    <clefDef index="1"><adjust>-8</adjust><clefChar>57436</clefChar></clefDef>
  </clefOptions></options>
  <others>
    <clefList cmper="9" inci="0"><clef>1</clef></clefList>
    <clefList cmper="9" inci="1"><clef>0</clef><xEduPos>2048</xEduPos></clefList>"#,
            )
            .replace(
                "<shapeType>slurAuto</shapeType><entryBased/>\n      <startTermSeg><endPt><inst>1</inst><meas>1</meas><entryNum>1</entryNum>",
                "<shapeType>dashSlurAuto</shapeType><entryBased/>\n      <startTermSeg><endPt><inst>1</inst><meas>1</meas><entryNum>1</entryNum>",
            );
        let score = FinaleFormat.read(&musx(&enigma)).unwrap();
        let first = &score.parts[0].measures[0];
        // Index 1 is a soprano clef in this file's own table.
        assert_eq!(first.attributes.clef, Some(Clef::Soprano));
        assert_eq!(
            first.clef_changes,
            [scores_core::ClefChange {
                staff: 0,
                position: 2.0,
                clef: Clef::Treble
            }]
        );
        assert_eq!(
            first.attributes.time_signature.map(|t| t.symbol),
            Some(scores_core::TimeSymbol::Common)
        );
        let Event::Note(n) = &first.voices[0].events[0] else {
            panic!("expected a note");
        };
        assert_eq!(n.slur, Slur::Start);
        assert_eq!(n.slur_style, scores_core::LineStyle::Dashed);
    }

    #[test]
    fn reads_credits_short_names_rehearsal_marks_and_lyrics() {
        let enigma = document("<abbrvName>9</abbrvName>")
            .replace(
                "  </others>",
                r#"    <textBlock cmper="9"><textID>10</textID></textBlock>
    <markingsCategory cmper="6"><categoryType>rehearsalMarks</categoryType></markingsCategory>
    <textExprDef cmper="5"><textIDKey>5</textIDKey><categoryID>6</categoryID><rehearsalMarkStyle>letters</rehearsalMarkStyle></textExprDef>
    <measExprAssign cmper="1" inci="2"><textExprID>5</textExprID><staffAssign>-1</staffAssign></measExprAssign>
    <measExprAssign cmper="1" inci="3"><textExprID>5</textExprID><staffAssign>1</staffAssign></measExprAssign>
    <measExprAssign cmper="2" inci="0"><textExprID>5</textExprID><staffAssign>-1</staffAssign></measExprAssign>
  </others>"#,
            )
            .replace(
                "  </details>",
                r#"    <lyrDataVerse entnum="1" inci="0"><lyricNumber>1</lyricNumber><syll>1</syll></lyrDataVerse>
    <lyrDataVerse entnum="2" inci="0"><lyricNumber>1</lyricNumber><syll>2</syll></lyrDataVerse>
    <lyrDataVerse entnum="3" inci="0"><lyricNumber>1</lyricNumber><syll>3</syll><wext>120</wext></lyrDataVerse>
  </details>"#,
            )
            .replace(
                "  </texts>",
                r#"    <fileInfo type="subtitle">A Subtitle</fileInfo>
    <fileInfo type="copyright">(c) 2026</fileInfo>
    <blockText number="10">^fontid(1)Cl.</blockText>
    <expression number="5">^fontTxt(Times,4096)^rehearsal()</expression>
    <verse number="1">^fontTxt(Times,4096)Hal-le-lu</verse>
  </texts>"#,
            );
        let mut losses = LossReport::new();
        let score = FinaleFormat
            .read_reporting(&musx(&enigma), &mut losses)
            .unwrap();
        // The first mark is assigned twice; it still counts once.
        assert_eq!(losses.get("several rehearsal marks in a measure"), 0);
        assert_eq!(score.credits.subtitle.as_deref(), Some("A Subtitle"));
        assert_eq!(score.credits.copyright.as_deref(), Some("(c) 2026"));
        let part = &score.parts[0];
        assert_eq!(part.short_name.as_deref(), Some("Cl."));
        // Automatic marks count up in their style.
        assert_eq!(part.measures[0].rehearsal_mark.as_deref(), Some("A"));
        assert_eq!(part.measures[1].rehearsal_mark.as_deref(), Some("B"));
        let lyrics: Vec<(String, scores_core::Syllabic, bool)> = part.measures[0].voices[0]
            .events
            .iter()
            .filter_map(|e| match e {
                Event::Note(n) => n.lyrics.first(),
                Event::Chord(notes) => notes[0].lyrics.first(),
                Event::Rest(_) => None,
            })
            .map(|l| (l.text.clone(), l.syllabic, l.extend))
            .collect();
        use scores_core::Syllabic::*;
        assert_eq!(
            lyrics,
            [
                ("Hal".into(), Begin, false),
                ("le".into(), Middle, false),
                ("lu".into(), End, true)
            ]
        );
    }

    #[test]
    fn reads_technical_marks_arpeggios_and_glissandos() {
        use scores_core::{Arpeggio, Spanner, SpannerKind, Technical};
        let enigma = document("")
            .replace(
                "  </others>",
                r#"    <articDef cmper="3"><charMain>58898</charMain></articDef>
    <articDef cmper="4"><charMain>59521</charMain></articDef>
    <articDef cmper="5"><charMain>58933</charMain><copyMode/></articDef>
    <smartShape cmper="4"><shapeType>glissando</shapeType><entryBased/>
      <startTermSeg><endPt><inst>1</inst><meas>1</meas><entryNum>1</entryNum></endPt></startTermSeg>
      <endTermSeg><endPt><inst>1</inst><meas>1</meas><entryNum>2</entryNum></endPt></endTermSeg></smartShape>
  </others>"#,
            )
            .replace(
                r#"<articAssign entnum="6" inci="0">"#,
                r#"<articAssign entnum="1" inci="1"><articDef>3</articDef></articAssign>
    <articAssign entnum="1" inci="2"><articDef>4</articDef></articAssign>
    <articAssign entnum="2" inci="0"><articDef>5</articDef></articAssign>
    <articAssign entnum="6" inci="0">"#,
            );
        let mut losses = LossReport::new();
        let score = FinaleFormat
            .read_reporting(&musx(&enigma), &mut losses)
            .unwrap();
        assert!(losses.is_empty(), "{losses}");
        let events = &score.parts[0].measures[0].voices[0].events;
        let Event::Note(first) = &events[0] else {
            panic!("expected a note");
        };
        assert_eq!(first.technical, [Technical::UpBow, Technical::Fingering(1)]);
        let glissando = SpannerKind::Glissando { wavy: true };
        assert!(first.spanners.contains(&Spanner::start(glissando.clone())));
        let Event::Chord(chord) = &events[1] else {
            panic!("expected a chord");
        };
        assert_eq!(chord[0].arpeggio, Some(Arpeggio::Up));
        assert!(chord[0].spanners.contains(&Spanner::stop(glissando)));
    }

    #[test]
    fn reads_multi_staff_instruments_and_cross_staff_notes() {
        // A second staff with a whole note, joined to the first as one
        // instrument; the first entry's note is crossed down to it.
        let enigma = document("")
            .replace(
                "<instUsed cmper=\"0\" inci=\"0\"><inst>1</inst></instUsed>",
                "<instUsed cmper=\"0\" inci=\"0\"><inst>1</inst></instUsed>\
                 <instUsed cmper=\"0\" inci=\"1\"><inst>2</inst></instUsed>\
                 <staffSpec cmper=\"2\"/>\
                 <frameSpec cmper=\"2\" inci=\"0\"><startEntry>8</startEntry><endEntry>8</endEntry></frameSpec>\
                 <multiStaffInstGroup cmper=\"1\"><staffNum1>1</staffNum1><staffNum2>2</staffNum2></multiStaffInstGroup>",
            )
            .replace(
                "<articAssign entnum=\"1\"",
                "<gfhold cmper1=\"2\" cmper2=\"1\"><clefID>3</clefID><frame1>2</frame1></gfhold>\
                 <crossStaff entnum=\"1\" inci=\"0\"><noteID>1</noteID><instrument>2</instrument></crossStaff>\
                 <articAssign entnum=\"1\"",
            )
            .replace(
                "  </entries>",
                "<entry entnum=\"8\" prev=\"0\" next=\"0\"><dura>4096</dura><isValid/><isNote/>\
                 <note id=\"1\"><harmLev>-7</harmLev></note></entry></entries>",
            );
        let mut losses = LossReport::new();
        let score = FinaleFormat
            .read_reporting(&musx(&enigma), &mut losses)
            .unwrap();
        assert_eq!(score.parts.len(), 1);
        let part = &score.parts[0];
        assert_eq!(part.staves, 2);
        assert_eq!(part.name.as_deref(), Some("Clarinet in B♭"));
        let measure = &part.measures[0];
        assert_eq!(measure.attributes.clef_of(1), Some(Clef::Bass));
        let lower = measure.voices.iter().find(|v| v.staff == 1).unwrap();
        assert_eq!(lower.number, 2);
        assert_eq!(lower.events[0].duration().base, NoteValue::Whole);
        let Event::Note(crossed) = &measure.voices[0].events[0] else {
            panic!("expected a note")
        };
        assert_eq!(crossed.staff, Some(1));
        assert_eq!(losses.get("notes crossed to another instrument's staff"), 0);
    }

    #[test]
    fn reads_beams_stems_and_tablature() {
        let enigma = document(
            "<notationStyle>tab</notationStyle><fretInstID>1</fretInstID><capoPos>3</capoPos>",
        )
        .replace(
            "<textBlock cmper=\"2\">",
            "<fretInst cmper=\"1\"><string><pitch>64</pitch></string><string><pitch>59</pitch></string></fretInst><textBlock cmper=\"2\">",
        )
        .replace(
            "<entry entnum=\"1\" prev=\"0\" next=\"2\"><dura>1024</dura><numNotes>1</numNotes><isValid/><isNote/>",
            "<entry entnum=\"1\" prev=\"0\" next=\"2\"><dura>1024</dura><numNotes>1</numNotes><isValid/><isNote/><freezeStem/><upStem/>",
        );
        let mut losses = LossReport::new();
        let score = FinaleFormat
            .read_reporting(&musx(&enigma), &mut losses)
            .unwrap();
        let part = &score.parts[0];
        assert_eq!(part.capo, 3);
        assert_eq!(
            part.tuning,
            vec![Pitch::new(Step::E, 0, 4), Pitch::new(Step::B, 0, 3)]
        );
        assert_eq!(part.measures[0].attributes.clef, Some(Clef::Tab));
        let events = &part.measures[0].voices[0].events;
        let first = |e: &Event| e.notes()[0].clone();
        assert_eq!(first(&events[0]).stem, Some(scores_core::Stem::Up));
        // Quarters aren't beamed; the triplet's rest splits off its two
        // eighths, beamed together.
        assert_eq!(first(&events[0]).beam, None);
        assert_eq!(first(&events[4]).beam, Some(scores_core::Beam::Begin));
        assert_eq!(first(&events[5]).beam, Some(scores_core::Beam::End));
    }

    #[test]
    fn transposes_to_written_pitch() {
        let clarinet = "<transposition><keysig><interval>1</interval><adjust>2</adjust></keysig></transposition>";
        let score = FinaleFormat.read(&musx(&document(clarinet))).unwrap();
        let part = &score.parts[0];
        assert_eq!(
            part.instrument.transposition,
            Transposition {
                diatonic: -1,
                chromatic: -2
            }
        );
        // Concert C major/E-flat major are written D major/F major.
        assert_eq!(
            part.measures[0].attributes.key_signature.map(|k| k.fifths),
            Some(2)
        );
        assert_eq!(
            part.measures[1].attributes.key_signature.map(|k| k.fifths),
            Some(-1)
        );
        let Event::Note(note) = &part.measures[0].voices[0].events[0] else {
            panic!("expected a note")
        };
        assert_eq!(note.pitch, Pitch::new(Step::D, 0, 4));
    }

    #[test]
    fn rejects_other_files() {
        assert!(FinaleFormat.read(b"not a zip").is_err());
        assert!(FinaleFormat.write(&Score::default()).is_err());
    }

    #[test]
    fn plain_score_loses_nothing() {
        let mut losses = LossReport::new();
        FinaleFormat
            .read_reporting(&musx(&document("")), &mut losses)
            .unwrap();
        assert!(losses.is_empty(), "{losses}");
    }

    #[test]
    fn reports_what_is_not_read() {
        let enigma = document("")
            .replace(
                "  </others>",
                r#"    <articDef cmper="3"><charMain>57344</charMain></articDef>
    <measExprAssign cmper="2" inci="0"><textExprID>2</textExprID><staffAssign>1</staffAssign></measExprAssign>
    <textExprDef cmper="2"><textIDKey>2</textIDKey></textExprDef>
    <smartShape cmper="4"><shapeType>octaveUp</shapeType>
      <startTermSeg><endPt><inst>1</inst><meas>1</meas></endPt></startTermSeg>
      <endTermSeg><endPt><inst>1</inst><meas>1</meas><edu>2048</edu></endPt></endTermSeg></smartShape>
  </others>"#,
            )
            .replace(
                r#"<articAssign entnum="6" inci="0">"#,
                r#"<articAssign entnum="2" inci="0"><articDef>3</articDef></articAssign>
    <articAssign entnum="6" inci="0">"#,
            )
            .replace(
                "  </details>",
                r#"    <gfhold cmper1="1" cmper2="2"><clefID>7</clefID></gfhold>
  </details>"#,
            )
            .replace(
                "  </texts>",
                r#"    <expression number="2">^fontTxt(Times,4096)^size(12)^nfx(2)dolce</expression>
  </texts>"#,
            );
        let mut losses = LossReport::new();
        let score = FinaleFormat
            .read_reporting(&musx(&enigma), &mut losses)
            .unwrap();
        assert_eq!(losses.get("text directions"), 0, "{losses}");
        assert_eq!(score.parts[0].measures[1].directions[0].text, "dolce");
        assert_eq!(
            losses.get("unrecognized articulation symbols"),
            1,
            "{losses}"
        );
        // The octave line over the first half is an ottava now.
        assert_eq!(losses.get("ottavas"), 0, "{losses}");
        let Event::Note(first) = &score.parts[0].measures[0].voices[0].events[0] else {
            panic!("expected a note");
        };
        assert!(first.spanners.contains(&scores_core::Spanner::start(
            scores_core::SpannerKind::Ottava(1)
        )));
        // Clef 7 of the default table is the baritone F clef.
        assert_eq!(
            score.parts[0].measures[1].attributes.clef,
            Some(Clef::BaritoneF)
        );
    }
}
