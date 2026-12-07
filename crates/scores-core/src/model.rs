//! Format-agnostic in-memory representation of a music score.
//!
//! Every format plugin reads into and writes out of this model, so it only
//! captures what is reasonably common across notation and performance
//! formats: pitched/rested events grouped into voices and measures, with
//! enough metadata (key, time signature, clef, tempo, dynamics,
//! articulations, ornaments, chord symbols, repeats) to round-trip between e.g. MusicXML,
//! MEI, ABC, MIDI and Guitar Pro. Not every format can carry every part of
//! this model - each plugin documents which parts it actually reads/writes.

use crate::chord_symbol::{ChordRoot, ChordSymbol};
use std::borrow::Cow;

/// A complete score: metadata plus one part per instrument/voice staff.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Score {
    pub title: Option<String>,
    pub composer: Option<String>,
    /// Further credits: subtitle, lyricist, arranger, copyright.
    pub credits: Credits,
    pub parts: Vec<Part>,
    /// Further pieces (movements, songs) in the same file, after this one,
    /// each a score of its own (their own `pieces` empty).
    pub pieces: Vec<Score>,
}

/// A score's credits beyond its title and composer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Credits {
    pub subtitle: Option<String>,
    pub lyricist: Option<String>,
    pub arranger: Option<String>,
    pub copyright: Option<String>,
}

impl Credits {
    /// Each credit that is set, with its kind.
    pub fn iter(&self) -> impl Iterator<Item = (CreditKind, &str)> {
        [
            (CreditKind::Subtitle, &self.subtitle),
            (CreditKind::Lyricist, &self.lyricist),
            (CreditKind::Arranger, &self.arranger),
            (CreditKind::Copyright, &self.copyright),
        ]
        .into_iter()
        .filter_map(|(kind, text)| Some((kind, text.as_deref()?)))
    }

    pub fn get(&self, kind: CreditKind) -> Option<&str> {
        match kind {
            CreditKind::Subtitle => self.subtitle.as_deref(),
            CreditKind::Lyricist => self.lyricist.as_deref(),
            CreditKind::Arranger => self.arranger.as_deref(),
            CreditKind::Copyright => self.copyright.as_deref(),
        }
    }
}

/// Which of [`Credits`]' fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreditKind {
    Subtitle,
    Lyricist,
    Arranger,
    Copyright,
}

impl Score {
    /// This score with every part at concert pitch (see
    /// [`Part::at_concert_pitch`]), for formats that only store sounding
    /// pitch. Borrowed as is if no part transposes. Further
    /// [`Score::pieces`] are kept as they are.
    pub fn at_concert_pitch(&self) -> Cow<'_, Score> {
        if self
            .parts
            .iter()
            .all(|p| p.instrument.transposition.is_none())
        {
            return Cow::Borrowed(self);
        }
        Cow::Owned(Score {
            pieces: self.pieces.clone(),
            title: self.title.clone(),
            composer: self.composer.clone(),
            credits: self.credits.clone(),
            parts: self
                .parts
                .iter()
                .map(|p| p.at_concert_pitch().into_owned())
                .collect(),
        })
    }
}

impl Score {
    /// This score with every multi-staff part split into one part per
    /// staff, for formats with one staff per part: each staff's voices,
    /// clefs, clef changes and directions go to its own part (the first
    /// keeps the part's id and names, later ones get `-2`, `-3`, ... ids
    /// and no names), cross-staff notes stay in their voice's staff, and a
    /// staff with no voice in a measure gets rests filling it. Borrowed as
    /// is if no part has several staves. Further [`Score::pieces`] are kept
    /// as they are.
    pub fn with_single_staff_parts(&self) -> Cow<'_, Score> {
        if !self.parts.iter().any(Part::is_multi_staff) {
            return Cow::Borrowed(self);
        }
        let mut parts = Vec::new();
        for part in &self.parts {
            if !part.is_multi_staff() {
                parts.push(part.clone());
                continue;
            }
            let last = part.staff_count() - 1;
            for staff in 0..=last {
                parts.push(part.staff_as_part(staff, last));
            }
        }
        Cow::Owned(Score {
            pieces: self.pieces.clone(),
            title: self.title.clone(),
            composer: self.composer.clone(),
            credits: self.credits.clone(),
            parts,
        })
    }
}

impl Part {
    /// One part on the staves of `staves` (top first), for readers of
    /// formats that keep each staff apart: the first part's id, names,
    /// instrument and measures, joined by the others' voices (numbered on
    /// after the ones before), clefs, clef changes and directions, each on
    /// its staff. Signatures, barlines, navigation and rehearsal marks are
    /// every staff's alike; the first part's are kept. Notes already
    /// placed on a staff of their own ([`Note::staff`]) keep it, counted in
    /// the joined part; one placed on its voice's staff is cleared.
    /// The joined part takes a name from a later staff if it has none.
    pub fn from_staves(staves: Vec<Part>) -> Part {
        let mut staves = staves.into_iter();
        let mut joined = staves.next().unwrap_or_default();
        for part in staves {
            let first = joined.staff_count();
            joined.staves = first + part.staff_count();
            if joined.name.is_none() {
                joined.name = part.name;
                joined.short_name = joined.short_name.take().or(part.short_name);
            }
            let offset = joined
                .measures
                .iter()
                .flat_map(|m| &m.voices)
                .map(|v| v.number)
                .max()
                .unwrap_or(0);
            // Measures only a later staff has join as they are, without
            // the music (added below).
            for measure in part.measures.iter().skip(joined.measures.len()) {
                let mut attributes = measure.attributes.clone();
                attributes.clef = None;
                attributes.lower_clefs.clear();
                joined.measures.push(Measure {
                    number: measure.number,
                    attributes,
                    voices: Vec::new(),
                    barline: measure.barline.clone(),
                    navigation: measure.navigation.clone(),
                    clef_changes: Vec::new(),
                    directions: Vec::new(),
                    rehearsal_mark: measure.rehearsal_mark.clone(),
                });
            }
            for (into, measure) in joined.measures.iter_mut().zip(part.measures) {
                for staff in 0..part.staves.max(1) {
                    let clef = measure.attributes.clef_of(staff);
                    into.attributes.set_clef(first + staff, clef);
                }
                into.voices
                    .extend(measure.voices.into_iter().map(|v| Voice {
                        number: v.number.saturating_add(offset),
                        staff: first + v.staff,
                        ..v
                    }));
                into.clef_changes
                    .extend(measure.clef_changes.into_iter().map(|c| ClefChange {
                        staff: first + c.staff,
                        ..c
                    }));
                into.clef_changes
                    .sort_by(|a, b| a.position.total_cmp(&b.position));
                into.directions
                    .extend(measure.directions.into_iter().map(|d| Direction {
                        staff: first + d.staff,
                        ..d
                    }));
                into.directions
                    .sort_by(|a, b| a.position.total_cmp(&b.position));
            }
        }
        for voice in joined.measures.iter_mut().flat_map(|m| &mut m.voices) {
            let home = voice.staff;
            for note in voice.events.iter_mut().flat_map(Event::notes_mut) {
                if note.staff == Some(home) {
                    note.staff = None;
                }
            }
        }
        joined
    }

    /// Staff `staff` of this part as a single-staff part (see
    /// [`Score::with_single_staff_parts`]); `last` is the last staff, which
    /// also takes voices on staves past it.
    fn staff_as_part(&self, staff: u8, last: u8) -> Part {
        let on_staff = |s: u8| s.min(last) == staff;
        let measures = self
            .measures
            .iter()
            .map(|m| {
                let mut voices: Vec<Voice> = m
                    .voices
                    .iter()
                    .filter(|v| on_staff(v.staff))
                    .cloned()
                    .collect();
                for (i, voice) in voices.iter_mut().enumerate() {
                    voice.number = i as u8 + 1;
                    voice.staff = 0;
                    for note in voice.events.iter_mut().flat_map(Event::notes_mut) {
                        note.staff = None;
                    }
                }
                if voices.is_empty() {
                    voices.push(Voice {
                        number: 1,
                        staff: 0,
                        events: rests_like_longest(&m.voices),
                    });
                }
                let mut attributes = m.attributes.clone();
                attributes.clef = m.attributes.clef_of(staff);
                attributes.lower_clefs.clear();
                Measure {
                    voices,
                    attributes,
                    clef_changes: m
                        .clef_changes
                        .iter()
                        .filter(|c| on_staff(c.staff))
                        .map(|c| ClefChange { staff: 0, ..*c })
                        .collect(),
                    directions: m
                        .directions
                        .iter()
                        .filter(|d| on_staff(d.staff))
                        .map(|d| Direction {
                            staff: 0,
                            ..d.clone()
                        })
                        .collect(),
                    number: m.number,
                    barline: m.barline.clone(),
                    navigation: m.navigation.clone(),
                    rehearsal_mark: m.rehearsal_mark.clone(),
                }
            })
            .collect();
        let first = staff == 0;
        Part {
            id: if first {
                self.id.clone()
            } else {
                format!("{}-{}", self.id, staff + 1)
            },
            name: self.name.clone().filter(|_| first),
            short_name: self.short_name.clone().filter(|_| first),
            measures,
            instrument: self.instrument,
            staves: 1,
            tuning: self.tuning.clone(),
            capo: self.capo,
        }
    }
}

/// Rests as long as the longest of `voices`: plain whole to 64th rests
/// where they add up to it exactly, else one per timed event of that
/// voice, of its duration (so a measure of triplets is filled exactly).
fn rests_like_longest(voices: &[Voice]) -> Vec<Event> {
    let timed = |v: &Voice| -> Vec<Duration> {
        v.events
            .iter()
            .filter(|e| !e.is_grace())
            .map(Event::duration)
            .collect()
    };
    let length = |d: &[Duration]| -> f64 { d.iter().map(Duration::quarter_length).sum() };
    let Some(longest) = voices
        .iter()
        .map(timed)
        .max_by(|a, b| length(a).total_cmp(&length(b)))
    else {
        return Vec::new();
    };
    let mut left = length(&longest);
    let mut plain = Vec::new();
    for value in NoteValue::COMMON {
        let rest = Duration::new(value);
        while left >= rest.quarter_length() - 1e-9 {
            plain.push(rest);
            left -= rest.quarter_length();
        }
    }
    let durations = if left.abs() < 1e-9 { plain } else { longest };
    durations
        .into_iter()
        .map(|d| Event::Rest(Rest::new(d)))
        .collect()
}

impl Score {
    /// This score as it sounds: cue notes (drawn for reference, never
    /// played) become rests of the same length, and cue grace notes go.
    /// Borrowed as is if there are none.
    pub fn without_cue_notes(&self) -> Cow<'_, Score> {
        let is_cue = |e: &Event| match e {
            Event::Note(n) => n.cue,
            Event::Chord(notes) => notes.first().is_some_and(|n| n.cue),
            Event::Rest(_) => false,
        };
        let any = self.parts.iter().any(|p| {
            p.measures
                .iter()
                .flat_map(|m| &m.voices)
                .any(|v| v.events.iter().any(is_cue))
        });
        if !any {
            return Cow::Borrowed(self);
        }
        let mut score = self.clone();
        for voice in score
            .parts
            .iter_mut()
            .flat_map(|p| &mut p.measures)
            .flat_map(|m| &mut m.voices)
        {
            voice.events = std::mem::take(&mut voice.events)
                .into_iter()
                .filter_map(|event| {
                    if !is_cue(&event) {
                        return Some(event);
                    }
                    let grace = match &event {
                        Event::Note(n) => n.grace,
                        Event::Chord(notes) => notes.first().is_some_and(|n| n.grace),
                        Event::Rest(_) => false,
                    };
                    (!grace).then(|| Event::Rest(Rest::new(event.duration())))
                })
                .collect();
        }
        Cow::Owned(score)
    }
}

/// A single instrument, made up of consecutive measures, on one staff or
/// several (a piano's grand staff, an organ's three).
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub id: String,
    pub name: Option<String>,
    /// The abbreviated name printed on later systems ("Fl.").
    pub short_name: Option<String>,
    pub measures: Vec<Measure>,
    /// What the part is played on: playback sound and transposition.
    pub instrument: Instrument,
    /// How many staves the part is written on (at least 1). Each voice
    /// sits on one of them ([`Voice::staff`]); clefs, clef changes and
    /// directions name theirs.
    pub staves: u8,
    /// A stringed instrument's open strings, highest (string 1) first:
    /// E4 B3 G3 D3 A2 E2 for a guitar. Empty for other instruments. A
    /// staff drawn as tablature has [`Clef::Tab`]; notes say where they
    /// are played in [`Note::tab`].
    pub tuning: Vec<Pitch>,
    /// The fret a capo clamps (`0`: none). Fret numbers count from the
    /// nut, not the capo.
    pub capo: u8,
}

impl Default for Part {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: None,
            short_name: None,
            measures: Vec::new(),
            instrument: Instrument::default(),
            staves: 1,
            tuning: Vec::new(),
            capo: 0,
        }
    }
}

impl Part {
    /// The number of staves, at least 1.
    pub fn staff_count(&self) -> u8 {
        self.staves.max(1)
    }

    /// Whether the part is written on more than one staff.
    pub fn is_multi_staff(&self) -> bool {
        self.staff_count() > 1
    }

    /// This part with its notes, key signatures and chord symbols at
    /// sounding pitch and no transposition left (a B♭ clarinet's written
    /// D major becomes C major), each measure spelled for its sounding key
    /// (see [`Transposition::for_written_key`]). A concert-pitch part is
    /// borrowed as is.
    pub fn at_concert_pitch(&self) -> Cow<'_, Part> {
        let transposition = self.instrument.transposition;
        if transposition.is_none() {
            return Cow::Borrowed(self);
        }
        let mut part = self.clone();
        part.instrument.transposition = Transposition::default();
        let mut written_key = KeySignature::default();
        for measure in &mut part.measures {
            if let Some(key) = &mut measure.attributes.key_signature {
                written_key = *key;
                *key = transposition.sounding_key(*key);
            }
            let transposition = transposition.for_written_key(written_key);
            for event in measure.voices.iter_mut().flat_map(|v| &mut v.events) {
                let notes = match event {
                    Event::Note(note) => std::slice::from_mut(note),
                    Event::Chord(notes) => notes.as_mut_slice(),
                    Event::Rest(rest) => {
                        rest.chord_symbol = rest
                            .chord_symbol
                            .as_ref()
                            .map(|c| transposition.sounding_chord(c));
                        continue;
                    }
                };
                for note in notes {
                    note.pitch = transposition.sounding(note.pitch);
                    note.chord_symbol = note
                        .chord_symbol
                        .as_ref()
                        .map(|c| transposition.sounding_chord(c));
                }
            }
        }
        Cow::Owned(part)
    }
}

/// A part's instrument, as far as formats commonly carry it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Instrument {
    /// General MIDI program, `0`-based (`73` flute, `71` clarinet, `40`
    /// violin); `None` if the format doesn't say.
    pub midi_program: Option<u8>,
    /// How the instrument sounds relative to its written notes. Pitches
    /// and key signatures in the model are always the written ones.
    pub transposition: Transposition,
}

/// A transposing instrument's interval from written to sounding pitch
/// (a B♭ clarinet sounds a major second lower: `diatonic: -1,
/// chromatic: -2`). The default is no transposition.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Transposition {
    /// Diatonic steps, negative downwards (`-8`: a ninth down).
    pub diatonic: i8,
    /// Semitones, negative downwards (`-14`: a major ninth down).
    pub chromatic: i8,
}

impl Transposition {
    /// The interval's position on the circle of fifths: what it adds to a
    /// written key signature to give the sounding one (`-2` for a B♭
    /// instrument, `-3` for an E♭ one).
    pub fn fifths(&self) -> i32 {
        7 * self.chromatic as i32 - 12 * self.diatonic as i32
    }

    pub fn is_none(&self) -> bool {
        self.diatonic == 0 && self.chromatic == 0
    }

    /// The nearest interval of `chromatic` semitones, for formats that may
    /// leave out the diatonic steps (`-2`: a major second down, `-3`: a
    /// minor third down).
    pub fn from_chromatic(chromatic: i8) -> Self {
        Self {
            diatonic: (chromatic as f32 * 7.0 / 12.0).round() as i8,
            chromatic,
        }
    }

    /// This interval respelled for music written in the key `written`:
    /// where the sounding key would pass seven sharps or flats, the interval
    /// grows or shrinks by a diminished second (the same pitch on the
    /// neighbouring letter), so that notes and key are spelled alike. A B♭
    /// instrument's G♭ major sounds as E major, its written G♭ as E, not F♭.
    pub fn for_written_key(&self, written: KeySignature) -> Transposition {
        let mut interval = *self;
        loop {
            match written.fifths as i32 + interval.fifths() {
                f if f > 7 => interval.diatonic += 1,
                f if f < -7 => interval.diatonic -= 1,
                _ => return interval,
            }
        }
    }

    /// This interval respelled for music sounding in the key `sounding`
    /// (see [`Self::for_written_key`]), for reading written pitches back.
    pub fn for_sounding_key(&self, sounding: KeySignature) -> Transposition {
        let mut interval = *self;
        loop {
            match sounding.fifths as i32 - interval.fifths() {
                f if f > 7 => interval.diatonic -= 1,
                f if f < -7 => interval.diatonic += 1,
                _ => return interval,
            }
        }
    }

    /// The sounding key signature of a written one, within seven sharps or
    /// flats (a B♭ instrument's E major sounds as D major).
    pub fn sounding_key(&self, written: KeySignature) -> KeySignature {
        KeySignature {
            fifths: (written.fifths as i32 + self.for_written_key(written).fifths()) as i8,
            ..written
        }
    }

    /// The sounding chord symbol of a written one: root and bass moved by
    /// the interval (a B♭ instrument's `D7/F#` sounds `C7/E`).
    pub fn sounding_chord(&self, written: &ChordSymbol) -> ChordSymbol {
        let move_root = |root: ChordRoot| {
            let pitch = Pitch::new(root.step, root.alter, 4)
                .transposed(self.diatonic as i32, self.chromatic as i32);
            ChordRoot::new(pitch.step, pitch.alter)
        };
        ChordSymbol {
            root: move_root(written.root),
            kind: written.kind.clone(),
            bass: written.bass.map(move_root),
        }
    }

    /// The written key signature of a sounding one, within seven sharps or
    /// flats.
    pub fn written_key(&self, sounding: KeySignature) -> KeySignature {
        KeySignature {
            fifths: (sounding.fifths as i32 - self.for_sounding_key(sounding).fifths()) as i8,
            ..sounding
        }
    }

    /// The sounding pitch of a written one (spelled by moving its letter
    /// `diatonic` steps).
    pub fn sounding(&self, written: Pitch) -> Pitch {
        written.transposed(self.diatonic as i32, self.chromatic as i32)
    }

    /// The written pitch of a sounding one.
    pub fn written(&self, sounding: Pitch) -> Pitch {
        sounding.transposed(-(self.diatonic as i32), -(self.chromatic as i32))
    }
}

/// One measure (bar) of music: one or more simultaneous [`Voice`]s, plus
/// whatever changes (attributes, barline, navigation marks) take effect at
/// this measure.
///
/// `attributes` only needs to be set on the measure where a value changes
/// (or the first measure, to establish the initial value) - readers/writers
/// that need the "current" value for every measure should track the last
/// seen attributes as they walk through a part.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Measure {
    pub number: u32,
    pub attributes: MeasureAttributes,
    pub voices: Vec<Voice>,
    pub barline: Barline,
    /// Navigation marks in this measure, in written order. Signs
    /// ([`Navigation::Segno`], [`Navigation::Coda`]) mark the measure's start;
    /// jumps, [`Navigation::Fine`] and [`Navigation::ToCoda`] take effect at
    /// its end.
    pub navigation: Vec<Navigation>,
    /// Clef changes within the measure, in time order (the clef at its
    /// start is [`MeasureAttributes::clef_of`] its staff). Each applies to
    /// every voice on its staff.
    pub clef_changes: Vec<ClefChange>,
    /// Text directions ("dolce", "rit.", "Solo") in this measure, in time
    /// order. Tempo and navigation marks, dynamics and chord symbols have
    /// their own fields and don't appear here.
    pub directions: Vec<Direction>,
    /// A rehearsal mark ("A", "12") at the measure's start.
    pub rehearsal_mark: Option<String>,
}

/// A text direction in a measure.
#[derive(Debug, Clone, PartialEq)]
pub struct Direction {
    /// Where it applies, in quarter notes from the measure's start.
    pub position: f64,
    pub text: String,
    pub placement: Placement,
    /// The staff it is written at (`0`: the part's top staff).
    pub staff: u8,
}

/// Whether a mark is written above or below the staff.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Placement {
    #[default]
    Above,
    Below,
}

/// A clef change partway through a measure.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClefChange {
    /// Where it takes effect, in quarter notes from the measure's start
    /// (always more than 0).
    pub position: f64,
    pub clef: Clef,
    /// The staff it is on (`0`: the part's top staff).
    pub staff: u8,
}

impl Measure {
    /// Convenience for the common single-voice case.
    pub fn single_voice(number: u32, attributes: MeasureAttributes, events: Vec<Event>) -> Self {
        Self {
            number,
            attributes,
            voices: vec![Voice {
                number: 1,
                staff: 0,
                events,
            }],
            barline: Barline::default(),
            navigation: Vec::new(),
            clef_changes: Vec::new(),
            directions: Vec::new(),
            rehearsal_mark: None,
        }
    }
}

/// An independent rhythmic stream within a measure. Multiple voices in the
/// same measure sound simultaneously; a single voice's own events are
/// sequential in time (chords handle simultaneity within one voice).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Voice {
    pub number: u8,
    /// The staff the voice is written on (`0`: the part's top staff). A
    /// note can still be drawn on another one ([`Note::staff`]).
    pub staff: u8,
    pub events: Vec<Event>,
}

/// Notation attributes that can change at the start of a measure.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeasureAttributes {
    pub time_signature: Option<TimeSignature>,
    pub key_signature: Option<KeySignature>,
    /// The top staff's clef (see [`MeasureAttributes::clef_of`]).
    pub clef: Option<Clef>,
    pub tempo: Option<Tempo>,
    /// The clefs of a multi-staff part's lower staves, by staff (`1` and
    /// up), in staff order.
    pub lower_clefs: Vec<(u8, Clef)>,
}

impl MeasureAttributes {
    /// The clef set at this measure's start on `staff` (`0`: the top one).
    pub fn clef_of(&self, staff: u8) -> Option<Clef> {
        if staff == 0 {
            return self.clef;
        }
        self.lower_clefs
            .iter()
            .find(|(s, _)| *s == staff)
            .map(|(_, c)| *c)
    }

    /// Sets (or with `None` clears) `staff`'s clef at this measure's start.
    pub fn set_clef(&mut self, staff: u8, clef: Option<Clef>) {
        if staff == 0 {
            self.clef = clef;
            return;
        }
        self.lower_clefs.retain(|(s, _)| *s != staff);
        if let Some(clef) = clef {
            let at = self.lower_clefs.partition_point(|(s, _)| *s < staff);
            self.lower_clefs.insert(at, (staff, clef));
        }
    }
}

/// A single musical event occupying part of a voice's timeline.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Note(Note),
    /// Two or more notes sounding together for the same duration.
    Chord(Vec<Note>),
    Rest(Rest),
}

impl Event {
    /// The event's notes (none for a rest).
    pub fn notes(&self) -> &[Note] {
        match self {
            Event::Note(note) => std::slice::from_ref(note),
            Event::Chord(notes) => notes,
            Event::Rest(_) => &[],
        }
    }

    /// The event's notes, mutably (none for a rest).
    pub fn notes_mut(&mut self) -> &mut [Note] {
        match self {
            Event::Note(note) => std::slice::from_mut(note),
            Event::Chord(notes) => notes,
            Event::Rest(_) => &mut [],
        }
    }

    /// Whether this is a grace note or chord (taking no time).
    pub fn is_grace(&self) -> bool {
        self.notes().first().is_some_and(|n| n.grace)
    }

    pub fn duration(&self) -> Duration {
        match self {
            Event::Note(n) => n.duration,
            Event::Chord(notes) => notes.first().map(|n| n.duration).unwrap_or_default(),
            Event::Rest(r) => r.duration,
        }
    }

    /// The chord symbol attached to this event (for a chord: its first note's).
    pub fn chord_symbol(&self) -> Option<&ChordSymbol> {
        match self {
            Event::Note(n) => n.chord_symbol.as_ref(),
            Event::Chord(notes) => notes.first().and_then(|n| n.chord_symbol.as_ref()),
            Event::Rest(r) => r.chord_symbol.as_ref(),
        }
    }

    /// Attaches `symbol` to this event (for a chord: to its first note).
    pub fn set_chord_symbol(&mut self, symbol: Option<ChordSymbol>) {
        match self {
            Event::Note(n) => n.chord_symbol = symbol,
            Event::Chord(notes) => {
                if let Some(first) = notes.first_mut() {
                    first.chord_symbol = symbol;
                }
            }
            Event::Rest(r) => r.chord_symbol = symbol,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub pitch: Pitch,
    pub duration: Duration,
    pub tie: Tie,
    /// A grace note borrows no time from the measure: readers/writers that
    /// sum event durations to track a time cursor must skip it entirely.
    pub grace: bool,
    /// A grace note drawn with a slash through its stem (an acciaccatura,
    /// played as short as possible) rather than without (an appoggiatura).
    /// Meaningless unless `grace` is set.
    pub grace_slash: bool,
    /// A cue note: drawn small, for reference (another part's line), and
    /// not played.
    pub cue: bool,
    pub fermata: bool,
    pub articulations: Vec<Articulation>,
    pub ornaments: Vec<Ornament>,
    /// A dynamic marking (mf, f, sfz, ...) beginning at this note.
    pub dynamic: Option<Dynamic>,
    /// A crescendo/diminuendo hairpin starting or stopping at this note.
    pub wedge: Option<Wedge>,
    /// A chord symbol (lead-sheet harmony, e.g. `Cmaj7`) written above this
    /// note. In an [`Event::Chord`] it is carried by the first note only.
    pub chord_symbol: Option<ChordSymbol>,
    /// A slur starting and/or ending at this note (in an
    /// [`Event::Chord`]: on its first note). Slurs pair up within a voice.
    pub slur: Slur,
    /// How the slur starting at this note is drawn.
    pub slur_style: LineStyle,
    pub notehead: Notehead,
    /// The lyric syllables sung on this note, one per verse (in an
    /// [`Event::Chord`]: on its first note).
    pub lyrics: Vec<Lyric>,
    /// Technical marks: fingerings, string numbers, bowings, harmonics.
    pub technical: Vec<Technical>,
    /// The chord is rolled (in an [`Event::Chord`]: on its first note).
    pub arpeggio: Option<Arpeggio>,
    /// Lines starting or stopping at this note (ottavas, pedal, glissandos,
    /// ...; in an [`Event::Chord`]: on its first note). Each pairs with the
    /// next stop of its kind in the voice, like slurs.
    pub spanners: Vec<Spanner>,
    /// The staff the note is drawn on when not its voice's (cross-staff
    /// notes in a piano part; in an [`Event::Chord`] each note has its
    /// own). Slurs, hairpins and lines in the voice follow it there.
    pub staff: Option<u8>,
    /// Where a stringed instrument plays it (see [`Part::tuning`]).
    pub tab: Option<TabPosition>,
    /// How the note is beamed to its neighbours (in an [`Event::Chord`]:
    /// on its first note); `None` leaves it to the default beaming.
    pub beam: Option<Beam>,
    /// The stem's direction, if fixed (in an [`Event::Chord`]: on its
    /// first note); `None` leaves it to the default.
    pub stem: Option<Stem>,
}

/// Where a note is played on a stringed instrument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TabPosition {
    /// The string, from `1` (the highest, [`Part::tuning`]'s first).
    pub string: u8,
    /// The fret, from the nut (`0`: the open string).
    pub fret: u8,
}

/// A note's place in a beam group, for beaming set by hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Beam {
    /// The first note of a beam group.
    Begin,
    /// A note inside one.
    Continue,
    /// The last note of one.
    End,
    /// Not beamed at all: drawn with its own flag.
    Unbeamed,
}

/// A stem's direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stem {
    Up,
    Down,
}

impl Note {
    /// A plain note with no articulations/ornaments/dynamics - the common case.
    pub fn new(pitch: Pitch, duration: Duration, tie: Tie) -> Self {
        Self {
            pitch,
            duration,
            tie,
            grace: false,
            grace_slash: false,
            cue: false,
            fermata: false,
            articulations: Vec::new(),
            ornaments: Vec::new(),
            dynamic: None,
            wedge: None,
            chord_symbol: None,
            slur: Slur::None,
            slur_style: LineStyle::Solid,
            notehead: Notehead::Normal,
            lyrics: Vec::new(),
            technical: Vec::new(),
            arpeggio: None,
            spanners: Vec::new(),
            staff: None,
            tab: None,
            beam: None,
            stem: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rest {
    pub duration: Duration,
    pub fermata: bool,
    /// A cue rest: drawn small, as part of a cue passage.
    pub cue: bool,
    /// A chord symbol written above this rest (common in lead sheets).
    pub chord_symbol: Option<ChordSymbol>,
    /// A dynamic marking (mf, f, sfz, ...) beginning at this rest.
    pub dynamic: Option<Dynamic>,
    /// A crescendo/diminuendo hairpin starting or stopping at this rest.
    pub wedge: Option<Wedge>,
    /// Articulations on this rest (breath marks, caesuras, ...).
    pub articulations: Vec<Articulation>,
}

impl Rest {
    pub fn new(duration: Duration) -> Self {
        Self {
            duration,
            fermata: false,
            cue: false,
            chord_symbol: None,
            dynamic: None,
            wedge: None,
            articulations: Vec::new(),
        }
    }
}

/// Whether (and how) a note is tied to its neighbour(s).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tie {
    #[default]
    None,
    Start,
    Stop,
    /// Tied to both the previous and the next note.
    StartStop,
}

/// Whether a slur starts and/or ends at a note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Slur {
    #[default]
    None,
    Start,
    Stop,
    /// One slur ends here and the next starts.
    StopStart,
}

impl Slur {
    pub fn starts(self) -> bool {
        matches!(self, Slur::Start | Slur::StopStart)
    }

    pub fn stops(self) -> bool {
        matches!(self, Slur::Stop | Slur::StopStart)
    }

    pub fn from_flags(starts: bool, stops: bool) -> Self {
        match (starts, stops) {
            (true, true) => Slur::StopStart,
            (true, false) => Slur::Start,
            (false, true) => Slur::Stop,
            (false, false) => Slur::None,
        }
    }
}

/// A technical mark on a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Technical {
    UpBow,
    DownBow,
    /// A natural harmonic's small circle.
    Harmonic,
    /// An open string's "o".
    OpenString,
    /// A stopped (or muted) note's "+".
    Stopped,
    /// A finger number (0 the thumb, or a keyboard's 1-5).
    Fingering(u8),
    /// A circled string number, from 1 (the highest string).
    StringNumber(u8),
    Other(String),
}

/// How a chord is rolled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Arpeggio {
    /// A wavy line, no direction given (rolled upwards).
    #[default]
    Plain,
    Up,
    Down,
}

/// One end of a line between notes.
#[derive(Debug, Clone, PartialEq)]
pub struct Spanner {
    pub kind: SpannerKind,
    pub edge: SpanEdge,
}

impl Spanner {
    pub fn start(kind: SpannerKind) -> Self {
        Self {
            kind,
            edge: SpanEdge::Start,
        }
    }

    pub fn stop(kind: SpannerKind) -> Self {
        Self {
            kind,
            edge: SpanEdge::Stop,
        }
    }
}

/// Which end of a line a [`Spanner`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpanEdge {
    Start,
    Stop,
}

/// What a line between notes is.
#[derive(Debug, Clone, PartialEq)]
pub enum SpannerKind {
    /// An ottava bracket shifting the notes it spans `octaves` up (`1`
    /// 8va, `2` 15ma) or down (`-1`, `-2`) when drawn. Pitches are always
    /// the sounding ones: the ottava only changes where they're drawn.
    Ottava(i8),
    /// The sustain pedal held from the start to the stop: a "Ped." with a
    /// bracket if `line`, else "Ped." and release signs.
    Pedal { line: bool },
    /// A glissando from this note to the next: straight or wavy.
    Glissando { wavy: bool },
    /// Any other line between notes, with a text at its start ("cresc.",
    /// "rit.") if it continues one.
    Line {
        style: LineStyle,
        text: Option<String>,
    },
}

impl SpannerKind {
    /// Whether two kinds pair up (a stop ends a start of the same kind;
    /// texts and styles needn't match).
    pub fn pairs_with(&self, other: &SpannerKind) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

/// One syllable of a lyric verse, on the note it is sung to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lyric {
    /// The verse, from 1.
    pub verse: u8,
    pub text: String,
    /// Where the syllable sits in its word (what follows it: a hyphen
    /// after [`Syllabic::Begin`] and [`Syllabic::Middle`]).
    pub syllabic: Syllabic,
    /// Held over the following notes: an extender line after it.
    pub extend: bool,
    /// A label printed before the syllable, as at a verse's start ("1.",
    /// "Chorus:").
    pub label: Option<String>,
}

impl Lyric {
    /// A whole one-syllable word in `verse`.
    pub fn new(verse: u8, text: impl Into<String>) -> Self {
        Self {
            verse,
            text: text.into(),
            syllabic: Syllabic::Single,
            extend: false,
            label: None,
        }
    }
}

/// A syllable's place in its word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Syllabic {
    /// A whole word.
    #[default]
    Single,
    /// The first syllable of several.
    Begin,
    Middle,
    /// The last syllable of several.
    End,
}

impl Syllabic {
    /// Whether a hyphen follows (the word goes on).
    pub fn continues(self) -> bool {
        matches!(self, Syllabic::Begin | Syllabic::Middle)
    }

    /// The place of a syllable after one of `previous` (whether that word
    /// went on), followed by a hyphen if `continues`.
    pub fn after(previous_continues: bool, continues: bool) -> Self {
        match (previous_continues, continues) {
            (false, false) => Syllabic::Single,
            (false, true) => Syllabic::Begin,
            (true, true) => Syllabic::Middle,
            (true, false) => Syllabic::End,
        }
    }
}

/// How a line (a slur, a bracket) is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineStyle {
    #[default]
    Solid,
    Dotted,
    Dashed,
}

/// A notehead's shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Notehead {
    #[default]
    Normal,
    /// An x (also a heavy x), as for spoken or percussive notes.
    Cross,
    /// An x in a circle.
    CircledCross,
    Diamond,
    Triangle,
    Square,
    /// A slash (rhythm notation).
    Slash,
}

/// A dynamic marking. `Other` mirrors a format's own open-ended
/// "other-dynamics"/free-text extension point, not an escape hatch for
/// unhandled common cases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dynamic {
    P,
    Pp,
    Ppp,
    Pppp,
    Ppppp,
    Pppppp,
    F,
    Ff,
    Fff,
    Ffff,
    Fffff,
    Ffffff,
    Mp,
    Mf,
    Sf,
    Sfp,
    Sfpp,
    Fp,
    Rf,
    Rfz,
    Sfz,
    Sffz,
    Fz,
    N,
    Pf,
    Sfzp,
    Other(String),
}

/// A crescendo/diminuendo hairpin marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wedge {
    CrescendoStart,
    DiminuendoStart,
    Stop,
}

/// An articulation/accent mark on a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Articulation {
    Accent,
    StrongAccent,
    Staccato,
    Tenuto,
    DetachedLegato,
    Staccatissimo,
    Spiccato,
    Scoop,
    Plop,
    Doit,
    Falloff,
    BreathMark,
    Caesura,
    Stress,
    Unstress,
    SoftAccent,
    Other(String),
}

/// An ornament on a note. `Tremolo` carries the number of tremolo marks
/// (slashes/beams).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ornament {
    TrillMark,
    Turn,
    DelayedTurn,
    InvertedTurn,
    DelayedInvertedTurn,
    VerticalTurn,
    InvertedVerticalTurn,
    Shake,
    WavyLine,
    Mordent,
    InvertedMordent,
    Schleifer,
    Tremolo(u8),
    /// A two-note tremolo alternating this note with the next, with that
    /// many strokes between them. Each note's duration is the time it
    /// takes; both are drawn with twice its value (two half notes in the
    /// time of one).
    TremoloPair(u8),
    Haydn,
    Other(String),
}

/// A pitch in scientific pitch notation (`octave` 4 contains middle C).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pitch {
    pub step: Step,
    /// Semitone alteration: -2 (double flat) ..= 2 (double sharp).
    pub alter: i8,
    pub octave: i8,
}

impl Pitch {
    pub fn new(step: Step, alter: i8, octave: i8) -> Self {
        Self {
            step,
            alter,
            octave,
        }
    }

    /// Converts to a MIDI note number (middle C / C4 = 60).
    pub fn to_midi_number(&self) -> i32 {
        (self.octave as i32 + 1) * 12 + self.step.semitone() as i32 + self.alter as i32
    }

    /// This pitch moved by `diatonic` letter steps and `chromatic`
    /// semitones, its accidental following from both.
    pub fn transposed(&self, diatonic: i32, chromatic: i32) -> Self {
        let index = self.step.index() as i32 + 7 * self.octave as i32 + diatonic;
        let step = Step::ALL[index.rem_euclid(7) as usize];
        let octave = index.div_euclid(7);
        let natural = (octave + 1) * 12 + step.semitone() as i32;
        let alter = self.to_midi_number() + chromatic - natural;
        Self {
            step,
            alter: alter as i8,
            octave: octave as i8,
        }
    }

    /// Builds the pitch closest to `midi_number`, spelled using sharps
    /// (or flats, if `prefer_flats` is set) rather than double accidentals.
    pub fn from_midi_number(midi_number: i32, prefer_flats: bool) -> Self {
        let octave = midi_number.div_euclid(12) - 1;
        let semitone = midi_number.rem_euclid(12) as u8;
        let (step, alter) = if prefer_flats {
            FLAT_SPELLING[semitone as usize]
        } else {
            SHARP_SPELLING[semitone as usize]
        };
        Self {
            step,
            alter,
            octave: octave as i8,
        }
    }
}

/// Diatonic step name, without accidental or octave.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Step {
    C,
    D,
    E,
    F,
    G,
    A,
    B,
}

impl Step {
    /// All steps, from C upwards.
    pub const ALL: [Step; 7] = [
        Step::C,
        Step::D,
        Step::E,
        Step::F,
        Step::G,
        Step::A,
        Step::B,
    ];

    /// Position within the octave (C=0 .. B=6).
    pub fn index(&self) -> usize {
        *self as usize
    }

    /// Semitones above C, ignoring accidentals (C=0 .. B=11).
    pub fn semitone(&self) -> u8 {
        match self {
            Step::C => 0,
            Step::D => 2,
            Step::E => 4,
            Step::F => 5,
            Step::G => 7,
            Step::A => 9,
            Step::B => 11,
        }
    }
}

const SHARP_SPELLING: [(Step, i8); 12] = [
    (Step::C, 0),
    (Step::C, 1),
    (Step::D, 0),
    (Step::D, 1),
    (Step::E, 0),
    (Step::F, 0),
    (Step::F, 1),
    (Step::G, 0),
    (Step::G, 1),
    (Step::A, 0),
    (Step::A, 1),
    (Step::B, 0),
];

const FLAT_SPELLING: [(Step, i8); 12] = [
    (Step::C, 0),
    (Step::D, -1),
    (Step::D, 0),
    (Step::E, -1),
    (Step::E, 0),
    (Step::F, 0),
    (Step::G, -1),
    (Step::G, 0),
    (Step::A, -1),
    (Step::A, 0),
    (Step::B, -1),
    (Step::B, 0),
];

/// The written note value a [`Duration`] is based on, before dots/tuplets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteValue {
    /// Eight whole notes.
    Maxima,
    /// Four whole notes.
    Long,
    /// Two whole notes (a double whole note).
    Breve,
    Whole,
    Half,
    Quarter,
    Eighth,
    Sixteenth,
    ThirtySecond,
    SixtyFourth,
    OneHundredTwentyEighth,
    TwoHundredFiftySixth,
}

impl NoteValue {
    /// All values, from longest to shortest.
    pub const ALL: [NoteValue; 12] = [
        NoteValue::Maxima,
        NoteValue::Long,
        NoteValue::Breve,
        NoteValue::Whole,
        NoteValue::Half,
        NoteValue::Quarter,
        NoteValue::Eighth,
        NoteValue::Sixteenth,
        NoteValue::ThirtySecond,
        NoteValue::SixtyFourth,
        NoteValue::OneHundredTwentyEighth,
        NoteValue::TwoHundredFiftySixth,
    ];

    /// The values in everyday use, whole to 64th, from longest to
    /// shortest: what quantization picks from.
    pub const COMMON: [NoteValue; 7] = [
        NoteValue::Whole,
        NoteValue::Half,
        NoteValue::Quarter,
        NoteValue::Eighth,
        NoteValue::Sixteenth,
        NoteValue::ThirtySecond,
        NoteValue::SixtyFourth,
    ];

    /// Length in quarter notes (a quarter note is `1.0`).
    pub fn quarter_length(&self) -> f64 {
        match self {
            NoteValue::Maxima => 32.0,
            NoteValue::Long => 16.0,
            NoteValue::Breve => 8.0,
            NoteValue::Whole => 4.0,
            NoteValue::Half => 2.0,
            NoteValue::Quarter => 1.0,
            NoteValue::Eighth => 0.5,
            NoteValue::Sixteenth => 0.25,
            NoteValue::ThirtySecond => 0.125,
            NoteValue::SixtyFourth => 0.0625,
            NoteValue::OneHundredTwentyEighth => 0.03125,
            NoteValue::TwoHundredFiftySixth => 0.015625,
        }
    }

    /// The next shorter value (half as long), if any.
    pub fn shorter(self) -> Option<NoteValue> {
        let i = NoteValue::ALL.iter().position(|v| *v == self)?;
        NoteValue::ALL.get(i + 1).copied()
    }

    /// The next longer value (twice as long), if any.
    pub fn longer(self) -> Option<NoteValue> {
        let i = NoteValue::ALL.iter().position(|v| *v == self)?;
        i.checked_sub(1).map(|i| NoteValue::ALL[i])
    }
}

/// An irregular grouping such as a triplet: `actual` notes played in the
/// time of `normal` notes (e.g. a triplet eighth is `actual: 3, normal: 2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tuplet {
    pub actual: u8,
    pub normal: u8,
}

/// A rhythmic duration: a base note value, optional augmentation dots and an
/// optional tuplet ratio.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Duration {
    pub base: NoteValue,
    pub dots: u8,
    pub tuplet: Option<Tuplet>,
}

impl Default for Duration {
    fn default() -> Self {
        Duration::new(NoteValue::Quarter)
    }
}

impl Duration {
    pub fn new(base: NoteValue) -> Self {
        Self {
            base,
            dots: 0,
            tuplet: None,
        }
    }

    pub fn dotted(base: NoteValue, dots: u8) -> Self {
        Self {
            base,
            dots,
            tuplet: None,
        }
    }

    /// Length in quarter notes, taking dots and tuplet ratio into account.
    pub fn quarter_length(&self) -> f64 {
        let mut length = self.base.quarter_length();
        let mut addend = length;
        for _ in 0..self.dots {
            addend /= 2.0;
            length += addend;
        }
        if let Some(tuplet) = self.tuplet {
            length *= tuplet.normal as f64 / tuplet.actual as f64;
        }
        length
    }

    /// Finds the plain (non-tuplet) duration - a [`NoteValue::COMMON`]
    /// value with up to 2 augmentation dots - whose length in quarter notes
    /// is closest to `quarter_length`.
    ///
    /// Used by formats like MIDI that only carry an absolute time span and
    /// need it re-quantized into a notated duration.
    pub fn from_quarter_length_quantized(quarter_length: f64) -> Self {
        let mut best = Duration::new(NoteValue::Quarter);
        let mut best_diff = f64::MAX;
        for base in NoteValue::COMMON {
            for dots in 0..=2u8 {
                let candidate = Duration::dotted(base, dots);
                let diff = (candidate.quarter_length() - quarter_length).abs();
                if diff < best_diff {
                    best_diff = diff;
                    best = candidate;
                }
            }
        }
        best
    }
}

/// Clef in effect for a staff. Pitches are always the ones the notes have
/// under it: a tenor's C4 under [`Clef::TrebleOctaveDown`] is drawn in the
/// third space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Clef {
    #[default]
    Treble,
    Bass,
    Alto,
    Tenor,
    Percussion,
    /// Treble clef with an 8 below (tenor voice, guitar).
    TrebleOctaveDown,
    /// Treble clef with an 8 above (piccolo).
    TrebleOctaveUp,
    /// Bass clef with an 8 below (double bass).
    BassOctaveDown,
    /// Bass clef with an 8 above.
    BassOctaveUp,
    /// Treble clef with a 15 below.
    TrebleTwoOctavesDown,
    /// Treble clef with a 15 above.
    TrebleTwoOctavesUp,
    /// C clef on the bottom line.
    Soprano,
    /// C clef on the second line.
    MezzoSoprano,
    /// C clef on the top line.
    BaritoneC,
    /// F clef on the middle line.
    BaritoneF,
    /// G clef on the bottom line.
    FrenchViolin,
    /// A tablature staff's "TAB" sign.
    Tab,
    /// No clef drawn (a staff whose clef is hidden or blank); notes sit as
    /// under a treble clef.
    Blank,
}

impl Clef {
    /// The clef without its octave mark.
    pub fn base(self) -> Clef {
        match self {
            Clef::TrebleOctaveDown
            | Clef::TrebleOctaveUp
            | Clef::TrebleTwoOctavesDown
            | Clef::TrebleTwoOctavesUp => Clef::Treble,
            Clef::BassOctaveDown | Clef::BassOctaveUp => Clef::Bass,
            other => other,
        }
    }

    /// Octaves the clef's mark shifts by: `-1` for an 8 below, `1` above,
    /// `±2` for a 15.
    pub fn octave_change(self) -> i8 {
        match self {
            Clef::TrebleTwoOctavesDown => -2,
            Clef::TrebleOctaveDown | Clef::BassOctaveDown => -1,
            Clef::TrebleOctaveUp | Clef::BassOctaveUp => 1,
            Clef::TrebleTwoOctavesUp => 2,
            _ => 0,
        }
    }

    /// `base` with an octave mark of `octaves` (`-2` to `2` for treble,
    /// `-1` to `1` for bass); other clefs, and other shifts, keep no mark.
    pub fn with_octave_change(base: Clef, octaves: i8) -> Clef {
        match (base.base(), octaves) {
            (Clef::Treble, -2) => Clef::TrebleTwoOctavesDown,
            (Clef::Treble, -1) => Clef::TrebleOctaveDown,
            (Clef::Treble, 1) => Clef::TrebleOctaveUp,
            (Clef::Treble, 2) => Clef::TrebleTwoOctavesUp,
            (Clef::Bass, -1) => Clef::BassOctaveDown,
            (Clef::Bass, 1) => Clef::BassOctaveUp,
            (base, _) => base,
        }
    }

    /// The clef sign and the staff line it sits on (1 is the bottom line),
    /// as MusicXML and MEI describe clefs: `('G', 2)` for treble. `None`
    /// for percussion, tab and blank clefs, which mark no pitch.
    pub fn sign_and_line(self) -> Option<(char, u8)> {
        Some(match self.base() {
            Clef::Treble => ('G', 2),
            Clef::FrenchViolin => ('G', 1),
            Clef::Bass => ('F', 4),
            Clef::BaritoneF => ('F', 3),
            Clef::Soprano => ('C', 1),
            Clef::MezzoSoprano => ('C', 2),
            Clef::Alto => ('C', 3),
            Clef::Tenor => ('C', 4),
            Clef::BaritoneC => ('C', 5),
            _ => return None,
        })
    }

    /// The pitched clef with `sign` on `line` and an octave mark of
    /// `octaves`, if the model has it.
    pub fn from_sign_and_line(sign: char, line: u8, octaves: i8) -> Option<Clef> {
        let base = match (sign.to_ascii_uppercase(), line) {
            ('G', 2) => Clef::Treble,
            ('G', 1) => Clef::FrenchViolin,
            ('F', 4) => Clef::Bass,
            ('F', 3) => Clef::BaritoneF,
            ('C', 1) => Clef::Soprano,
            ('C', 2) => Clef::MezzoSoprano,
            ('C', 3) => Clef::Alto,
            ('C', 4) => Clef::Tenor,
            ('C', 5) => Clef::BaritoneC,
            _ => return None,
        };
        let clef = Clef::with_octave_change(base, octaves);
        (clef.octave_change() == octaves).then_some(clef)
    }

    /// Whether notes under this clef have pitches to read (not a
    /// percussion, tab or blank staff).
    pub fn is_pitched(self) -> bool {
        self.sign_and_line().is_some()
    }
}

/// A time signature. `beats`/`beat_type` always hold the measure's total
/// (3+2/8 is 5/8; 3/8+2/4 is 7/8), so code that only needs the meter's
/// length can ignore how it is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeSignature {
    pub beats: u8,
    pub beat_type: u8,
    /// Drawn as a symbol (common or cut time) rather than numbers.
    pub symbol: TimeSymbol,
    /// For a composite meter, the groups it is drawn as.
    pub composite: Option<CompositeMeter>,
}

impl TimeSignature {
    /// A plain `beats`/`beat_type` signature drawn as numbers.
    pub const fn new(beats: u8, beat_type: u8) -> Self {
        Self {
            beats,
            beat_type,
            symbol: TimeSymbol::Numbers,
            composite: None,
        }
    }

    /// The same meter as `other`, however each is drawn.
    pub fn same_meter(&self, other: &TimeSignature) -> bool {
        self.beats == other.beats && self.beat_type == other.beat_type
    }
}

impl Default for TimeSignature {
    fn default() -> Self {
        Self::new(4, 4)
    }
}

/// How a time signature is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TimeSymbol {
    #[default]
    Numbers,
    /// 𝄴 for 4/4.
    Common,
    /// 𝄵 (alla breve) for 2/2.
    Cut,
    /// Only the numerator.
    SingleNumber,
}

/// A composite meter's groups, each `beats` of `beat_type` (3+2/8 is
/// `[(3, 8), (2, 8)]`; 3/8+2/4 is `[(3, 8), (2, 4)]`). Holds up to
/// [`CompositeMeter::MAX_GROUPS`] groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompositeMeter {
    groups: [(u8, u8); CompositeMeter::MAX_GROUPS],
    len: u8,
}

impl CompositeMeter {
    pub const MAX_GROUPS: usize = 8;

    /// The meter of `groups`, if there are 2 to [`Self::MAX_GROUPS`].
    pub fn new(groups: &[(u8, u8)]) -> Option<Self> {
        if !(2..=Self::MAX_GROUPS).contains(&groups.len()) {
            return None;
        }
        let mut out = Self {
            groups: [(0, 0); Self::MAX_GROUPS],
            len: groups.len() as u8,
        };
        out.groups[..groups.len()].copy_from_slice(groups);
        Some(out)
    }

    pub fn groups(&self) -> &[(u8, u8)] {
        &self.groups[..self.len as usize]
    }

    /// Whether every group shares one beat type (3+2/8), so it can be drawn
    /// with one denominator.
    pub fn shares_beat_type(&self) -> bool {
        self.groups().windows(2).all(|w| w[0].1 == w[1].1)
    }

    /// The total as one signature (3/8+2/4 is 7/8), if it fits in a `u8`.
    pub fn total(&self) -> Option<TimeSignature> {
        let beat_type = self.groups().iter().map(|g| g.1 as u32).max()?;
        let beats: u32 = self
            .groups()
            .iter()
            .map(|&(b, t)| (b as u32 * beat_type).checked_div(t as u32))
            .sum::<Option<u32>>()?;
        let mut time = TimeSignature::new(u8::try_from(beats).ok()?, beat_type as u8);
        time.composite = Some(*self);
        Some(time)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Major,
    Minor,
    Ionian,
    Dorian,
    Phrygian,
    Lydian,
    Mixolydian,
    Aeolian,
    Locrian,
}

impl Mode {
    /// Fifths from the key signature's major tonic up to this mode's
    /// tonic: a key signature of `fifths` has its tonic `fifths + offset`
    /// fifths from C (D dorian: no sharps, tonic 2 fifths up; A minor 3).
    pub fn tonic_offset(self) -> i8 {
        match self {
            Mode::Major | Mode::Ionian => 0,
            Mode::Lydian => -1,
            Mode::Mixolydian => 1,
            Mode::Dorian => 2,
            Mode::Minor | Mode::Aeolian => 3,
            Mode::Phrygian => 4,
            Mode::Locrian => 5,
        }
    }

    /// Major or minor (the mode's nearest: major for Ionian, Lydian and
    /// Mixolydian, minor for the others), for formats with only those two.
    pub fn major_or_minor(self) -> Mode {
        match self {
            Mode::Major | Mode::Ionian | Mode::Lydian | Mode::Mixolydian => Mode::Major,
            _ => Mode::Minor,
        }
    }

    /// Whether this is a church mode (not plain major or minor).
    pub fn is_church_mode(self) -> bool {
        !matches!(self, Mode::Major | Mode::Minor)
    }
}

/// A key signature expressed as a position on the circle of fifths:
/// `fifths` is the number of sharps (positive) or flats (negative), 0 = C
/// major / A minor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeySignature {
    pub fifths: i8,
    pub mode: Mode,
}

impl KeySignature {
    /// The key's tonic, as a step and alteration (D dorian's is `(D, 0)`,
    /// C♯ minor's `(C, 1)`).
    pub fn tonic(&self) -> (Step, i8) {
        let position = self.fifths as i32 + self.mode.tonic_offset() as i32;
        // F C G D A E B, then the same with a sharp each time round.
        const ORDER: [Step; 7] = [
            Step::F,
            Step::C,
            Step::G,
            Step::D,
            Step::A,
            Step::E,
            Step::B,
        ];
        let index = position + 1;
        (
            ORDER[index.rem_euclid(7) as usize],
            index.div_euclid(7) as i8,
        )
    }
}

impl Default for KeySignature {
    fn default() -> Self {
        Self {
            fifths: 0,
            mode: Mode::Major,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tempo {
    /// Quarter notes per minute.
    pub bpm: f32,
}

impl Default for Tempo {
    fn default() -> Self {
        Self { bpm: 120.0 }
    }
}

/// The visual style of a barline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BarlineType {
    #[default]
    Regular,
    Dotted,
    Dashed,
    Heavy,
    LightLight,
    LightHeavy,
    HeavyLight,
    HeavyHeavy,
    /// Thin-thick-thin, as between two repeated sections.
    LightHeavyLight,
    Tick,
    Short,
    NoBarline,
}

/// A 1st/2nd (etc.) ending (volta) bracket. It is stored once, on the
/// [`Barline`] of the first measure it covers, and spans that measure plus
/// the following `measures - 1` measures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ending {
    /// Which pass(es) through the repeat this ending applies to, e.g. `[1]`
    /// or `[1, 2]`.
    pub numbers: Vec<u8>,
    /// How many measures the bracket covers, counting its first (at least 1).
    pub measures: u32,
    /// Whether the bracket's right end has a downward hook (usual for an
    /// ending that repeats back) rather than being left open (usual for the
    /// last ending).
    pub closed: bool,
}

/// The barline at the end of a measure: its visual style, repeat marks, and
/// any ending bracket.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Barline {
    pub kind: BarlineType,
    /// This measure begins a repeated section (a `|:` before it).
    pub repeat_start: bool,
    /// This measure ends a repeated section (a `:|` after it), with the
    /// number of times the section should be played (2 if unspecified).
    pub repeat_end: Option<u32>,
    /// An ending bracket beginning at this measure.
    pub ending: Option<Ending>,
}

/// A navigation/jump mark (D.C., D.S., Coda, Segno, Fine, ...) in a measure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Navigation {
    Segno,
    Coda,
    DaCapo,
    DaCapoAlFine,
    DaCapoAlCoda,
    DalSegno,
    DalSegnoAlFine,
    DalSegnoAlCoda,
    Fine,
    ToCoda,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn middle_c_is_midi_60() {
        let c4 = Pitch::new(Step::C, 0, 4);
        assert_eq!(c4.to_midi_number(), 60);
    }

    #[test]
    fn midi_round_trip_sharps() {
        for midi in 21..=108 {
            let pitch = Pitch::from_midi_number(midi, false);
            assert_eq!(pitch.to_midi_number(), midi);
        }
    }

    #[test]
    fn transposes_spelled_pitches() {
        let tenor_sax = Transposition {
            diatonic: -8,
            chromatic: -14,
        };
        // Written F#5 on a tenor saxophone sounds E4.
        let written = Pitch::new(Step::F, 1, 5);
        assert_eq!(tenor_sax.sounding(written), Pitch::new(Step::E, 0, 4));
        assert_eq!(tenor_sax.written(Pitch::new(Step::E, 0, 4)), written);
        assert_eq!(tenor_sax.fifths(), -2);
        let clarinet = Transposition {
            diatonic: -1,
            chromatic: -2,
        };
        // Written C5 sounds B-flat 4.
        assert_eq!(
            clarinet.sounding(Pitch::new(Step::C, 0, 5)),
            Pitch::new(Step::B, -1, 4)
        );
        let alto_sax = Transposition {
            diatonic: -5,
            chromatic: -9,
        };
        assert_eq!(alto_sax.fifths(), -3);
    }

    #[test]
    fn transposes_key_signatures() {
        let clarinet = Transposition::from_chromatic(-2);
        assert_eq!(
            clarinet,
            Transposition {
                diatonic: -1,
                chromatic: -2
            }
        );
        let e_major = KeySignature {
            fifths: 4,
            mode: Mode::Major,
        };
        let d_major = KeySignature {
            fifths: 2,
            ..e_major
        };
        assert_eq!(clarinet.sounding_key(e_major), d_major);
        assert_eq!(clarinet.written_key(d_major), e_major);
        // Written C# major on an E-flat instrument sounds E major, not
        // F-flat major.
        let alto_sax = Transposition::from_chromatic(-9);
        assert_eq!(alto_sax.diatonic, -5);
        let c_sharp = KeySignature {
            fifths: 7,
            ..e_major
        };
        assert_eq!(alto_sax.sounding_key(c_sharp).fifths, 4);
    }

    #[test]
    fn joins_staves_of_different_lengths_and_fills_triplets() {
        let triplet = Duration {
            tuplet: Some(Tuplet {
                actual: 3,
                normal: 2,
            }),
            ..Duration::new(NoteValue::Eighth)
        };
        let note = |d| Event::Note(Note::new(Pitch::new(Step::C, 0, 4), d, Tie::None));
        let upper = Part {
            measures: vec![Measure::single_voice(
                1,
                MeasureAttributes::default(),
                vec![note(triplet), note(triplet), note(triplet)],
            )],
            ..Part::default()
        };
        let lower = Part {
            measures: (1..=2)
                .map(|n| {
                    Measure::single_voice(
                        n,
                        MeasureAttributes::default(),
                        vec![note(Duration::new(NoteValue::Quarter))],
                    )
                })
                .collect(),
            ..Part::default()
        };
        let joined = Part::from_staves(vec![upper, lower]);
        // The lower staff's second measure isn't lost.
        assert_eq!(joined.measures.len(), 2);
        assert_eq!(joined.measures[1].voices[0].staff, 1);

        // Split again, the upper staff's empty second measure gets a
        // quarter rest.
        let score = Score {
            parts: vec![joined],
            ..Score::default()
        };
        let split = score.with_single_staff_parts();
        assert_eq!(
            split.parts[0].measures[1].voices[0].events,
            vec![Event::Rest(Rest::new(Duration::new(NoteValue::Quarter)))]
        );
        // Three triplet eighths make a quarter; two don't add up to plain
        // rests, so they're matched one by one.
        assert_eq!(
            rests_like_longest(&split.parts[0].measures[0].voices),
            vec![Event::Rest(Rest::new(Duration::new(NoteValue::Quarter)))]
        );
        let two = [Voice {
            number: 1,
            staff: 0,
            events: vec![note(triplet), note(triplet)],
        }];
        assert_eq!(
            rests_like_longest(&two),
            vec![Event::Rest(Rest::new(triplet)); 2]
        );
    }

    #[test]
    fn splits_multi_staff_parts() {
        let quarter = |octave| {
            Note::new(
                Pitch::new(Step::C, 0, octave),
                Duration::new(NoteValue::Quarter),
                Tie::None,
            )
        };
        let mut crossing = quarter(3);
        crossing.staff = Some(1);
        let mut attributes = MeasureAttributes {
            clef: Some(Clef::Treble),
            ..MeasureAttributes::default()
        };
        attributes.set_clef(1, Some(Clef::Bass));
        let mut first = Measure::single_voice(
            1,
            attributes,
            vec![Event::Note(quarter(5)), Event::Note(crossing)],
        );
        first.clef_changes.push(ClefChange {
            position: 1.0,
            clef: Clef::Treble,
            staff: 1,
        });
        // The lower staff has no voice in the second measure.
        let second = Measure::single_voice(
            2,
            MeasureAttributes::default(),
            vec![Event::Note(quarter(5)), Event::Note(quarter(5))],
        );
        first.voices.push(Voice {
            number: 2,
            staff: 1,
            events: vec![Event::Rest(Rest::new(Duration::new(NoteValue::Half)))],
        });
        let score = Score {
            parts: vec![Part {
                id: "P1".into(),
                name: Some("Piano".into()),
                staves: 2,
                measures: vec![first, second],
                ..Part::default()
            }],
            ..Score::default()
        };
        let split = score.with_single_staff_parts();
        let [upper, lower] = split.parts.as_slice() else {
            panic!("expected two parts");
        };
        assert_eq!((upper.id.as_str(), lower.id.as_str()), ("P1", "P1-2"));
        assert_eq!(lower.name, None);
        assert_eq!(upper.measures[0].attributes.clef, Some(Clef::Treble));
        assert_eq!(lower.measures[0].attributes.clef, Some(Clef::Bass));
        assert!(upper.measures[0].clef_changes.is_empty());
        assert_eq!(lower.measures[0].clef_changes[0].staff, 0);
        let Event::Note(crossed) = &upper.measures[0].voices[0].events[1] else {
            panic!("expected a note");
        };
        assert_eq!(crossed.staff, None);
        assert_eq!(
            lower.measures[1].voices[0].events,
            vec![Event::Rest(Rest::new(Duration::new(NoteValue::Half)))]
        );
        assert!(matches!(
            Score::default().with_single_staff_parts(),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn puts_parts_at_concert_pitch() {
        let mut note = Note::new(
            Pitch::new(Step::E, 0, 4),
            Duration::new(NoteValue::Quarter),
            Tie::None,
        );
        note.chord_symbol = ChordSymbol::parse("E");
        let mut part = Part {
            measures: vec![Measure::single_voice(
                1,
                MeasureAttributes {
                    key_signature: Some(KeySignature {
                        fifths: 2,
                        mode: Mode::Major,
                    }),
                    ..MeasureAttributes::default()
                },
                vec![Event::Note(note)],
            )],
            ..Part::default()
        };
        assert!(matches!(part.at_concert_pitch(), Cow::Borrowed(_)));

        part.instrument.transposition = Transposition::from_chromatic(-2);
        let concert = part.at_concert_pitch();
        assert!(concert.instrument.transposition.is_none());
        let measure = &concert.measures[0];
        assert_eq!(measure.attributes.key_signature.unwrap().fifths, 0);
        let Event::Note(note) = &measure.voices[0].events[0] else {
            panic!("expected a note")
        };
        assert_eq!(note.pitch, Pitch::new(Step::D, 0, 4));
        assert_eq!(note.chord_symbol, ChordSymbol::parse("D"));
    }

    #[test]
    fn spells_notes_like_a_wrapped_key() {
        // A B-flat clarinet in written G-flat major sounds in E major (not
        // F-flat major), so its written G-flat sounds as E, not F-flat.
        let clarinet = Transposition::from_chromatic(-2);
        let g_flat = KeySignature {
            fifths: -6,
            mode: Mode::Major,
        };
        let e_major = KeySignature {
            fifths: 4,
            ..g_flat
        };
        assert_eq!(clarinet.sounding_key(g_flat), e_major);
        let interval = clarinet.for_written_key(g_flat);
        let written = Pitch::new(Step::G, -1, 4);
        assert_eq!(interval.sounding(written), Pitch::new(Step::E, 0, 4));
        // Read back, E major needs no wrapping: it is written as F-sharp
        // major, its E as F-sharp - again key and notes alike.
        assert_eq!(clarinet.for_sounding_key(e_major), clarinet);
        assert_eq!(clarinet.written_key(e_major).fifths, 6);
        assert_eq!(
            clarinet.written(Pitch::new(Step::E, 0, 4)),
            Pitch::new(Step::F, 1, 4)
        );
        // Sounding C-sharp major would be written with nine sharps, so it
        // wraps to E-flat major, its C-sharp written as E-flat.
        let c_sharp = KeySignature {
            fifths: 7,
            ..g_flat
        };
        assert_eq!(clarinet.written_key(c_sharp).fifths, -3);
        assert_eq!(
            clarinet
                .for_sounding_key(c_sharp)
                .written(Pitch::new(Step::C, 1, 4)),
            Pitch::new(Step::E, -1, 4)
        );

        let mut note = Note::new(written, Duration::new(NoteValue::Quarter), Tie::None);
        note.chord_symbol = ChordSymbol::parse("Gb");
        let part = Part {
            measures: vec![Measure::single_voice(
                1,
                MeasureAttributes {
                    key_signature: Some(g_flat),
                    ..MeasureAttributes::default()
                },
                vec![Event::Note(note)],
            )],
            instrument: Instrument {
                transposition: clarinet,
                ..Instrument::default()
            },
            ..Part::default()
        };
        let concert = part.at_concert_pitch();
        let measure = &concert.measures[0];
        assert_eq!(measure.attributes.key_signature, Some(e_major));
        let Event::Note(note) = &measure.voices[0].events[0] else {
            panic!("expected a note")
        };
        assert_eq!(note.pitch, Pitch::new(Step::E, 0, 4));
        assert_eq!(note.chord_symbol, ChordSymbol::parse("E"));
    }

    #[test]
    fn transposes_chord_symbols() {
        let clarinet = Transposition::from_chromatic(-2);
        let written = ChordSymbol::parse("D7/F#").unwrap();
        assert_eq!(
            clarinet.sounding_chord(&written),
            ChordSymbol::parse("C7/E").unwrap()
        );
        let alto_sax = Transposition::from_chromatic(-9);
        assert_eq!(
            alto_sax.sounding_chord(&ChordSymbol::parse("Am").unwrap()),
            ChordSymbol::parse("Cm").unwrap()
        );
    }

    #[test]
    fn dotted_quarter_is_one_and_a_half_beats() {
        let d = Duration::dotted(NoteValue::Quarter, 1);
        assert_eq!(d.quarter_length(), 1.5);
    }

    #[test]
    fn triplet_eighth_length() {
        let d = Duration {
            base: NoteValue::Eighth,
            dots: 0,
            tuplet: Some(Tuplet {
                actual: 3,
                normal: 2,
            }),
        };
        assert!((d.quarter_length() - (1.0 / 3.0)).abs() < 1e-9);
    }

    #[test]
    fn quantizes_to_nearest_plain_duration() {
        let d = Duration::from_quarter_length_quantized(1.5);
        assert_eq!(d.base, NoteValue::Quarter);
        assert_eq!(d.dots, 1);
    }

    #[test]
    fn mode_tonics_and_clef_lines() {
        assert_eq!(Mode::Dorian.tonic_offset(), 2);
        assert_eq!(Mode::Minor.tonic_offset(), 3);
        assert_eq!(Mode::Lydian.major_or_minor(), Mode::Major);
        assert_eq!(Mode::Phrygian.major_or_minor(), Mode::Minor);
        assert_eq!(Clef::Soprano.sign_and_line(), Some(('C', 1)));
        assert_eq!(Clef::TrebleTwoOctavesDown.sign_and_line(), Some(('G', 2)));
        assert_eq!(
            Clef::from_sign_and_line('G', 2, -2),
            Some(Clef::TrebleTwoOctavesDown)
        );
        assert_eq!(Clef::from_sign_and_line('C', 2, 1), None);
        assert_eq!(Clef::from_sign_and_line('F', 3, 0), Some(Clef::BaritoneF));
        assert_eq!(Clef::Tab.sign_and_line(), None);
    }

    #[test]
    fn key_tonics() {
        let key = |fifths, mode| KeySignature { fifths, mode }.tonic();
        assert_eq!(key(0, Mode::Major), (Step::C, 0));
        assert_eq!(key(0, Mode::Dorian), (Step::D, 0));
        assert_eq!(key(4, Mode::Minor), (Step::C, 1));
        assert_eq!(key(-6, Mode::Major), (Step::G, -1));
        assert_eq!(key(7, Mode::Locrian), (Step::B, 1));
        assert_eq!(key(-7, Mode::Lydian), (Step::F, -1));
    }

    #[test]
    fn composite_meters_total_up() {
        let mixed = CompositeMeter::new(&[(3, 8), (2, 4)]).unwrap();
        assert!(!mixed.shares_beat_type());
        let total = mixed.total().unwrap();
        assert!(total.same_meter(&TimeSignature::new(7, 8)));
        assert_eq!(total.composite, Some(mixed));
        assert!(CompositeMeter::new(&[(3, 8)]).is_none());
    }

    #[test]
    fn note_values_step_by_halves() {
        assert_eq!(NoteValue::Whole.longer(), Some(NoteValue::Breve));
        assert_eq!(NoteValue::Maxima.longer(), None);
        assert_eq!(
            NoteValue::SixtyFourth.shorter(),
            Some(NoteValue::OneHundredTwentyEighth)
        );
        // Quantization keeps to whole..64th.
        assert_eq!(
            Duration::from_quarter_length_quantized(8.0).base,
            NoteValue::Whole
        );
    }

    #[test]
    fn single_voice_helper_wraps_events() {
        let measure = Measure::single_voice(
            1,
            MeasureAttributes::default(),
            vec![Event::Rest(Rest::new(Duration::default()))],
        );
        assert_eq!(measure.voices.len(), 1);
        assert_eq!(measure.voices[0].number, 1);
        assert_eq!(measure.voices[0].events.len(), 1);
    }
}
