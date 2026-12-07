//! EnigmaXML records to [`Score`].
//!
//! The music hangs off a staff x measure grid: `details/gfhold` (one per
//! staff and measure that has music) names up to four frames, one per
//! layer; each frame's entries ([`Document::frame_entries`]) become a
//! layer's voices.

use crate::convert::{self, EDU_PER_QUARTER};
use crate::markings::{self, CopyMark, FontKind, Mark, TextRun};
use finale_scores::details::{Gfhold, LyricKind, TupletDef};
use finale_scores::enigma_string::{self, FontRef};
use finale_scores::entries::Entry;
use finale_scores::others::{EndPt, StaffSpec};
use finale_scores::{Document, MusxFile};
use scores_core::{
    Barline, Beam, Clef, ClefChange, CompositeMeter, Credits, Direction, Duration, Event, Feature,
    Instrument, LineStyle, LossReport, Lyric, Measure, MeasureAttributes, Navigation, Note,
    Ornament, Part, Pitch, Placement as Side, Rest, Result, Score, ScoresError, Slur, Spanner,
    SpannerKind, SpannerType, Stem, Syllabic, Tempo, Tie, TimeSignature, TimeSymbol, Transposition,
    Tuplet, Voice, Wedge,
};
use std::cell::RefCell;
use std::collections::HashMap;

/// Reads a `.musx` file, noting in `losses` what the score holds that the
/// reader drops or approximates: text expressions that aren't dynamics,
/// tempo or navigation marks, articulations it doesn't recognize, smart
/// shapes other than slurs, hairpins and trills, and approximated clefs, keys, meters and note values.
pub fn read(data: &[u8], losses: &mut LossReport) -> Result<Score> {
    let file = MusxFile::from_bytes(data).map_err(|e| ScoresError::Parse(e.to_string()))?;
    let mut instruments = HashMap::new();
    for (group, staves) in file.document.multi_staff_instruments().iter().enumerate() {
        for (index, &staff) in staves.iter().enumerate() {
            instruments.insert(staff, (group, index as u8));
        }
    }
    let reader = Reader {
        doc: &file.document,
        losses: RefCell::new(std::mem::take(losses)),
        instruments,
        syllables: RefCell::new(HashMap::new()),
    };
    let score = reader.score();
    *losses = reader.losses.into_inner();
    score
}

struct Reader<'a> {
    doc: &'a Document,
    /// What was lost; behind a `RefCell` since the reader is otherwise
    /// read-only and lends out borrows of `doc` while it notes things.
    losses: RefCell<LossReport>,
    /// The staves of multi-staff instruments: each one's instrument (an
    /// index into [`Document::multi_staff_instruments`]) and staff index
    /// within it.
    instruments: HashMap<u32, (usize, u8)>,
    /// Each lyric text's syllables, split on first use.
    syllables: RefCell<HashMap<(LyricKind, u32), Vec<finale_scores::texts::Syllable>>>,
}

impl<'a> Reader<'a> {
    fn lose(&self, feature: &str) {
        self.losses.borrow_mut().note(feature);
    }

    fn score(&self) -> Result<Score> {
        let staff_ids = self.doc.score_staves();
        if staff_ids.is_empty() {
            return Err(ScoresError::Parse(
                "Finale file has no staves in its score".into(),
            ));
        }
        let directions = self.measure_directions();
        // Each staff as a part, then a multi-staff instrument's staves
        // joined into one.
        let mut groups: Vec<(Option<usize>, Vec<Part>)> = Vec::new();
        for &staff in &staff_ids {
            let part = self.part(staff, &staff_ids, &directions);
            let instrument = self.instruments.get(&staff).map(|&(group, _)| group);
            match groups.last_mut() {
                Some((last, staves)) if instrument.is_some() && *last == instrument => {
                    staves.push(part)
                }
                _ => groups.push((instrument, vec![part])),
            }
        }
        let parts = groups
            .into_iter()
            .enumerate()
            .map(|(i, (_, staves))| Part {
                id: format!("P{}", i + 1),
                ..Part::from_staves(staves)
            })
            .collect();
        Ok(Score {
            pieces: Vec::new(),
            credits: Credits {
                subtitle: self.file_info("subtitle"),
                lyricist: self.file_info("lyricist"),
                arranger: self.file_info("arranger"),
                copyright: self.file_info("copyright"),
            },
            title: self.file_info("title"),
            composer: self.file_info("composer"),
            parts,
        })
    }

    fn file_info(&self, kind: &str) -> Option<String> {
        let text = enigma_string::plain_text(self.doc.file_info(kind)?);
        (!text.is_empty()).then_some(text)
    }

    /// Tempo and navigation marks from text expressions, by measure
    /// number. They belong to the whole score, whichever staff Finale
    /// assigned them to, so every part gets them. A measure keeps its
    /// first tempo (by position).
    fn measure_directions(&self) -> HashMap<u32, Directions> {
        let mut out: HashMap<u32, Directions> = HashMap::new();
        let mut by_measure: Vec<_> = self.doc.others.meas_expr_assigns.iter().collect();
        // In measure order, so automatic rehearsal marks count up.
        by_measure.sort_by_key(|(measure, _)| **measure);
        let mut rehearsal_count = 0;
        for (&measure, assigns) in by_measure {
            let mut assigns: Vec<_> = assigns.iter().filter(|a| shown(a)).collect();
            assigns.sort_by_key(|a| a.horz_edu_off);
            let mut tempo_mark = None;
            let mut navigation = Vec::new();
            let mut rehearsal_mark = None;
            // The expression the measure's rehearsal mark came from: the
            // same mark assigned to several staves counts once.
            let mut rehearsal_def = None;
            for assign in assigns {
                let Some(text) = self.doc.text_expression(assign.text_expr_id) else {
                    continue;
                };
                if let Some(style) = self.rehearsal_style(assign.text_expr_id) {
                    if rehearsal_def == Some(assign.text_expr_id) {
                        continue;
                    }
                    rehearsal_def = Some(assign.text_expr_id);
                    rehearsal_count += 1;
                    let label = rehearsal_label(text, style, rehearsal_count, measure);
                    if rehearsal_mark.is_some() {
                        self.lose("several rehearsal marks in a measure");
                    } else if !label.is_empty() {
                        rehearsal_mark = Some(label);
                    }
                    continue;
                }
                let runs = self.expression_runs(text);
                if markings::dynamic(&runs).is_some() {
                    continue;
                }
                if let Some(mark) = markings::tempo(&runs) {
                    match tempo_mark {
                        None => tempo_mark = Some(mark),
                        Some(first) if first.tempo != mark.tempo => {
                            self.lose("tempo changes within a measure")
                        }
                        Some(_) => {}
                    }
                } else if let Some(nav) = markings::navigation(&runs)
                    && !navigation.contains(&nav)
                {
                    navigation.push(nav);
                }
            }
            if tempo_mark.is_some_and(|m| m.has_words) {
                self.lose("tempo texts");
            }
            if tempo_mark.is_some() || !navigation.is_empty() || rehearsal_mark.is_some() {
                // Signs mark the measure's start, so they go first.
                navigation.sort_by_key(|n| !matches!(n, Navigation::Segno | Navigation::Coda));
                out.insert(
                    measure,
                    Directions {
                        tempo: tempo_mark.map(|m| m.tempo),
                        navigation,
                        rehearsal_mark,
                    },
                );
            }
        }
        out
    }

    /// How a text expression numbers itself if it is a rehearsal mark
    /// (in the rehearsal-mark category, or with a rehearsal-mark style):
    /// its style, `""` for none.
    fn rehearsal_style(&self, def: u32) -> Option<&str> {
        let style = self
            .doc
            .others
            .text_expr_defs
            .get(&def)?
            .rehearsal_mark_style
            .as_deref();
        let in_category = self.doc.expression_category(def) == Some("rehearsalMarks");
        (in_category || style.is_some()).then(|| style.unwrap_or(""))
    }

    fn part(&self, staff: u32, staff_ids: &[u32], directions: &HashMap<u32, Directions>) -> Part {
        let spec = &self.doc.others.staff_specs[&staff];
        let keysig = spec.transposition.and_then(|t| t.keysig);
        let transposition = keysig.as_ref().and_then(convert::transposition);
        let simplify_key = !spec.transposition.is_some_and(|t| t.no_key_opt);

        let mut last = MeasureAttributes::default();
        let mut clef_index = spec.default_clef;
        // What the last measure's time and key signatures were made from,
        // so an approximated one is noted once where it starts.
        let mut last_time_source = None;
        let mut last_key_source = None;
        let mut last_clef_index = None;
        let mut placements = Vec::new();
        let mut lengths = Vec::new();
        let mut measures: Vec<Measure> = self
            .doc
            .others
            .meas_specs
            .iter()
            .enumerate()
            .map(|(i, meas)| {
                let number = meas.cmper;
                // A staff with independent time/key signatures overrides
                // the measure's own in `details/floats`.
                let floats = self.doc.details.floats.get(&(staff, number));
                let float_time = floats.filter(|f| spec.float_time && f.has_time);
                let source = float_time.map_or(&meas.time, |f| &f.time);
                let divbeat = source.divbeat;
                let time_source = Some((source.beats, divbeat, source.alt_num, source.alt_den));
                if time_source != last_time_source {
                    if source.alt_den {
                        self.lose("composite meters with mixed beat units");
                    }
                    last_time_source = time_source;
                }
                let beats = if source.alt_num {
                    self.composite_beats(source.beats)
                } else {
                    Some(source.beats)
                };
                // Composite denominators (3/8+2/4) aren't supported: such
                // measures get no time signature and no length limit.
                let beats = beats.filter(|_| !source.alt_den);
                let mut time = beats.and_then(|b| convert::time_signature(b, divbeat));
                if let Some(t) = &mut time {
                    if source.alt_num {
                        t.composite = self.composite_groups(source.beats, t.beat_type);
                    }
                    // The abbreviation is the measure's; a staff's own
                    // time signature isn't drawn abbreviated.
                    if float_time.is_none() && meas.abbrv_time {
                        t.symbol = match (t.beats, t.beat_type) {
                            (4, 4) => TimeSymbol::Common,
                            (2, 2) => TimeSymbol::Cut,
                            _ => TimeSymbol::Numbers,
                        };
                    }
                }
                let length = beats.map_or(f64::INFINITY, |b| (b * divbeat) as f64);
                let beats = beats.unwrap_or(0);
                let key_sig = floats
                    .filter(|f| spec.float_keys && f.has_key)
                    .and_then(|f| f.key_sig)
                    .or(meas.key_sig);
                let key_source = key_sig.map(|k| k.key);
                if key_source != last_key_source {
                    if let Some(k) = key_sig {
                        match k.linear() {
                            None => self.lose("custom key signatures, read as C major"),
                            // The high byte is the mode: 0 major, 1 minor.
                            Some(_) if (k.key as u16) >> 8 > 1 => {
                                self.lose("church modes, read as major")
                            }
                            Some(_) => {}
                        }
                    }
                    last_key_source = key_source;
                }
                let (concert_fifths, minor) =
                    key_sig.and_then(|k| k.linear()).unwrap_or((0, false));
                let (written_fifths, respell) = keysig
                    .unwrap_or_default()
                    .written_key(concert_fifths, simplify_key);
                let key = convert::key_signature(written_fifths, minor);
                let spelling = Spelling {
                    transposition,
                    respell,
                };
                let hold = self.doc.details.gfholds.get(&(staff, number));
                let mut later_clefs = Vec::new();
                if let Some(hold) = hold {
                    let (first, later) = self.measure_clefs(hold);
                    clef_index = first;
                    later_clefs = later;
                }
                if last_clef_index != Some(clef_index) {
                    self.note_clef_loss(clef_index);
                    last_clef_index = Some(clef_index);
                }
                let clef = self.clef(clef_index);
                let mut clef_changes = Vec::new();
                for (edu, index) in later_clefs {
                    if last_clef_index != Some(index) {
                        self.note_clef_loss(index);
                        last_clef_index = Some(index);
                    }
                    clef_changes.push(ClefChange {
                        staff: 0,
                        position: edu as f64 / EDU_PER_QUARTER,
                        clef: self.clef(index),
                    });
                    clef_index = index;
                }

                let shared = directions.get(&number);
                let attributes = MeasureAttributes {
                    lower_clefs: Vec::new(),
                    time_signature: changed(time, last.time_signature, i),
                    key_signature: changed(Some(key), last.key_signature, i),
                    clef: changed(Some(clef), last.clef, i),
                    tempo: shared.and_then(|d| d.tempo),
                };
                last.time_signature = time.or(last.time_signature);
                last.key_signature = Some(key);
                last.clef = Some(clef);

                let (mut voices, placed) = hold
                    .map(|h| self.voices(h, length, concert_fifths, minor, spelling))
                    .unwrap_or_default();
                placements.push(placed);
                lengths.push(length);
                if voices.is_empty() {
                    voices.push(Voice {
                        staff: 0,
                        number: 1,
                        events: vec![Event::Rest(Rest::new(measure_rest(beats * divbeat)))],
                    });
                }

                Measure {
                    directions: Vec::new(),
                    number,
                    attributes,
                    voices,
                    barline: Barline {
                        kind: convert::barline(meas.barline.as_deref()),
                        repeat_start: meas.for_rep_bar,
                        repeat_end: meas.bac_rep_bar.then_some(2),
                        ending: None,
                    },
                    navigation: shared.map(|d| d.navigation.clone()).unwrap_or_default(),
                    rehearsal_mark: shared.and_then(|d| d.rehearsal_mark.clone()),
                    clef_changes,
                }
            })
            .collect();

        let layout = PartLayout::new(&measures, placements, lengths);
        let staff_position = StaffPosition {
            staff,
            top: staff_ids.first() == Some(&staff),
            bottom: staff_ids.last() == Some(&staff),
        };
        self.apply_dynamics(staff_position, &mut measures, &layout);
        Self::sort_directions(&mut measures);
        self.apply_smart_shapes(staff, &mut measures, &layout);

        // A tablature staff: its clefs are the tab clef, its strings the
        // fretted instrument's (listed from string 1, the highest).
        let tablature = spec.is_tablature();
        let mut tuning = Vec::new();
        if tablature {
            for measure in &mut measures {
                if measure.attributes.clef.is_some() {
                    measure.attributes.clef = Some(Clef::Tab);
                }
                measure.clef_changes.clear();
            }
            tuning = self
                .doc
                .others
                .fret_insts
                .get(&spec.fret_inst_id)
                .map(|inst| {
                    inst.strings
                        .iter()
                        .map(|s| Pitch::from_midi_number(s.pitch as i32, false))
                        .collect()
                })
                .unwrap_or_default();
            self.lose("tablature strings and frets, left to the reading program");
        }
        Part {
            capo: if tablature {
                u8::try_from(spec.capo_pos).unwrap_or(0)
            } else {
                0
            },
            tuning,
            staves: 1,
            short_name: self.text_block_name(spec.abbrv_name),
            id: String::new(),
            name: self.staff_name(spec),
            measures,
            instrument: Instrument {
                midi_program: None,
                transposition: transposition.unwrap_or_default(),
            },
        }
    }

    /// The total beats of a composite numerator (2+2+3 is 7), if they're
    /// whole beats.
    fn composite_beats(&self, id: i64) -> Option<i64> {
        self.doc.others.time_uppers.get(&(id as u32))?.whole_beats()
    }

    /// A composite numerator's groups over `beat_type` (2+2+3/8).
    fn composite_groups(&self, id: i64, beat_type: u8) -> Option<CompositeMeter> {
        let upper = self.doc.others.time_uppers.get(&(id as u32))?;
        let groups: Vec<(u8, u8)> = upper
            .items
            .iter()
            .map(|item| Some((u8::try_from(item.integer).ok()?, beat_type)))
            .collect::<Option<_>>()?;
        CompositeMeter::new(&groups)
    }

    fn staff_name(&self, spec: &StaffSpec) -> Option<String> {
        self.text_block_name(spec.full_name)
    }

    fn text_block_name(&self, block: u32) -> Option<String> {
        let name = enigma_string::plain_text(self.doc.text_block(block)?);
        (!name.is_empty()).then_some(name)
    }

    /// The index of the clef at the start of a measure (`clefID`, or the
    /// first clef of a clef list), and the clef list's later changes as
    /// (EDU into the measure, index), in time order.
    fn measure_clefs(&self, hold: &Gfhold) -> (i64, Vec<(i64, i64)>) {
        let Some(list) = hold.clef_list_id else {
            return (hold.clef_id, Vec::new());
        };
        let Some(id) = list else {
            return (0, Vec::new());
        };
        let mut items: Vec<_> = self
            .doc
            .others
            .clef_lists
            .values()
            .filter(|c| c.cmper == id)
            .collect();
        items.sort_by_key(|c| (c.x_edu_pos, c.inci));
        let first = items
            .iter()
            .find(|c| c.inci == 0)
            .or(items.first())
            .map_or(0, |c| c.clef);
        let later = items
            .iter()
            .filter(|c| c.inci > 0 && c.x_edu_pos > 0)
            .map(|c| (c.x_edu_pos, c.clef))
            .collect();
        (first, later)
    }

    /// The clef at `index` in the file's clef table, read from its
    /// definition (Finale's default table if the file has none, or the
    /// definition is a shape or an unknown character).
    fn clef(&self, index: i64) -> Clef {
        u32::try_from(index)
            .ok()
            .and_then(|i| self.doc.clef_defs.get(&i))
            .and_then(convert::clef_from_def)
            .unwrap_or_else(|| convert::clef(index))
    }

    fn note_clef_loss(&self, index: i64) {
        let from_def = u32::try_from(index)
            .ok()
            .and_then(|i| self.doc.clef_defs.get(&i))
            .is_some_and(|d| convert::clef_from_def(d).is_some());
        if !from_def && let Some(loss) = convert::clef_loss(index) {
            self.lose(loss);
        }
    }

    /// Every layer's voice 1 and voice 2 (Finale's "V2" entries) as
    /// separate voices: layer `n` becomes voices `2n - 1` and `2n`.
    fn voices(
        &self,
        hold: &Gfhold,
        length: f64,
        fifths: i8,
        minor: bool,
        spelling: Spelling,
    ) -> (Vec<Voice>, Vec<Placement>) {
        let mut voices = Vec::new();
        let mut placements = Vec::new();
        for (layer, &frame) in (1..).zip(&hold.frames) {
            if frame == 0 {
                continue;
            }
            let mut streams = [LayerVoice::new(length), LayerVoice::new(length)];
            for entry in self.doc.frame_entries(frame) {
                let stream = &mut streams[entry.v2 as usize];
                let start = stream.elapsed;
                if let Some(event) = self.event(entry, hold.cmper1, stream, fifths, minor, spelling)
                {
                    stream.events.push(event);
                    stream.placed.push((start, entry.entnum));
                }
            }
            for (i, mut stream) in streams.into_iter().enumerate() {
                self.set_beams(&mut stream.events, &stream.placed);
                if !stream.events.is_empty() {
                    for (event, &(start, entnum)) in stream.placed.iter().enumerate() {
                        placements.push(Placement {
                            voice: voices.len(),
                            event,
                            layer,
                            start,
                            entnum,
                        });
                    }
                    voices.push(Voice {
                        staff: 0,
                        number: (2 * layer - 1 + i as u32) as u8,
                        events: stream.events,
                    });
                }
            }
        }
        (voices, placements)
    }

    fn event(
        &self,
        entry: &Entry,
        staff: u32,
        stream: &mut LayerVoice,
        fifths: i8,
        minor: bool,
        spelling: Spelling,
    ) -> Option<Event> {
        let dura = entry.dura;
        if !entry.is_valid || dura <= 0 {
            return None;
        }
        let grace = entry.grace_note;
        // Entries starting at or after the barline are workarounds for
        // beaming across it (the beam-over-barline plugin's hidden copies
        // of the next measure's notes), or overfill Finale doesn't play.
        if stream.is_past_end() {
            return None;
        }
        if entry.tuplet_start && !grace {
            let defs = self
                .doc
                .details
                .tuplet_defs
                .get(&entry.entnum)
                .map_or(&[][..], Vec::as_slice);
            // A zero-ratio tuplet takes its entry out of time: it's
            // Finale's trick for beaming across a barline, drawing a
            // non-playing copy of a note from the neighbouring measure.
            if defs.iter().any(TupletDef::is_zero) {
                return None;
            }
            stream.start_tuplets(defs);
        }
        let mut duration = convert::duration(dura);
        if let Some(loss) = convert::duration_loss(dura) {
            self.lose(loss);
        }
        let rest = entry.is_rest();
        if !grace {
            duration.tuplet = stream.tuplet();
            let remaining = stream.length - stream.elapsed;
            stream.advance(dura as f64);
            // A rest overrunning the barline is a full-measure rest drawn
            // as a whole rest whatever the meter: it fills what's left.
            if rest && stream.elapsed > stream.length + 0.5 {
                duration = Duration::from_quarter_length_quantized(remaining / EDU_PER_QUARTER);
            }
        }

        let notes: Vec<Note> = entry
            .notes
            .iter()
            .filter(|_| !rest)
            .map(|n| {
                let concert = convert::pitch(n.harm_lev, n.harm_alt, fifths, minor);
                let pitch = spelling.written(concert);
                let tie = match (n.tie_start, n.tie_end) {
                    (true, true) => Tie::StartStop,
                    (true, false) => Tie::Start,
                    (false, true) => Tie::Stop,
                    (false, false) => Tie::None,
                };
                let mut note = Note::new(pitch, duration, tie);
                note.staff = self.cross_staff(entry.entnum, n.id, staff);
                note.grace = grace;
                note.grace_slash = grace && entry.slash_grace;
                note
            })
            .collect();

        let mut event = match notes.len() {
            0 if grace => return None,
            0 => Event::Rest(Rest::new(duration)),
            1 => Event::Note(notes.into_iter().next()?),
            _ => Event::Chord(notes),
        };
        if let Some(note) = first_note_mut(&mut event) {
            note.lyrics = self.lyrics(entry.entnum);
            note.stem =
                entry
                    .freeze_stem
                    .then_some(if entry.up_stem { Stem::Up } else { Stem::Down });
        }
        for mark in self.articulations(entry.entnum) {
            match (&mut event, mark) {
                (Event::Rest(rest), Mark::Fermata) => rest.fermata = true,
                (Event::Rest(rest), Mark::Articulation(a)) => {
                    if !rest.articulations.contains(&a) {
                        rest.articulations.push(a);
                    }
                }
                (Event::Rest(_), _) => self.lose("marks on rests"),
                (event, mark) => {
                    // A chord's marks go on its first note, like the
                    // model's other chord-level markings.
                    let note = first_note_mut(event)?;
                    match mark {
                        Mark::Fermata => note.fermata = true,
                        Mark::Articulation(a) if !note.articulations.contains(&a) => {
                            note.articulations.push(a)
                        }
                        Mark::Ornament(o) if !note.ornaments.contains(&o) => note.ornaments.push(o),
                        Mark::Technical(t) if !note.technical.contains(&t) => {
                            note.technical.push(t)
                        }
                        Mark::Pedal(edge) => note.spanners.push(Spanner {
                            kind: SpannerKind::Pedal { line: false },
                            edge,
                        }),
                        Mark::Arpeggio(a) => note.arpeggio = Some(a),
                        _ => {}
                    }
                }
            }
        }
        Some(event)
    }

    /// The staff (within its instrument) note `note_id` of entry `entnum`
    /// on `staff` is crossed to, if any. One crossed to another
    /// instrument's staff stays on its own.
    fn cross_staff(&self, entnum: u32, note_id: u32, staff: u32) -> Option<u8> {
        let target = self.doc.cross_staff(entnum, note_id)?;
        if target == staff {
            return None;
        }
        let home = self.instruments.get(&staff).map(|&(group, _)| group);
        match self.instruments.get(&target) {
            Some(&(group, index)) if home == Some(group) => Some(index),
            _ => {
                self.lose("notes crossed to another instrument's staff");
                None
            }
        }
    }

    /// Beams `events` (a voice's, in one measure, placed from the entries
    /// in `placed`) as Finale stores them: notes shorter than a quarter
    /// are beamed together until an entry flagged as a beam's start, a
    /// rest or a longer note; one alone is unbeamed. Grace notes are left
    /// to the default.
    fn set_beams(&self, events: &mut [Event], placed: &[(f64, u32)]) {
        fn flush(events: &mut [Event], group: &mut Vec<usize>) {
            let last = group.len().saturating_sub(1);
            for (k, &i) in group.iter().enumerate() {
                if let Some(note) = first_note_mut(&mut events[i]) {
                    note.beam = Some(match k {
                        _ if last == 0 => Beam::Unbeamed,
                        0 => Beam::Begin,
                        _ if k == last => Beam::End,
                        _ => Beam::Continue,
                    });
                }
            }
            group.clear();
        }
        let mut group = Vec::new();
        for (i, &(_, entnum)) in placed.iter().enumerate() {
            let Some(entry) = self.doc.entries.get(&entnum) else {
                continue;
            };
            if events.get(i).is_none_or(Event::is_grace) {
                continue;
            }
            let beamable = !entry.is_rest() && (entry.dura as f64) < EDU_PER_QUARTER;
            if !beamable || entry.beam {
                flush(events, &mut group);
            }
            if beamable {
                group.push(i);
            }
        }
        flush(events, &mut group);
    }

    /// An entry's lyric syllables. Verses, choruses and sections number
    /// their lines alike; each is read as the verse of its number.
    fn lyrics(&self, entnum: u32) -> Vec<Lyric> {
        let Some(assigns) = self.doc.details.lyric_assigns.get(&entnum) else {
            return Vec::new();
        };
        let mut out: Vec<Lyric> = Vec::new();
        for assign in assigns {
            let key = (assign.kind, assign.lyric_number);
            let mut cache = self.syllables.borrow_mut();
            // Each lyric text is split into syllables once.
            let syllables = cache.entry(key).or_insert_with(|| {
                self.doc
                    .texts
                    .lyrics
                    .get(&key)
                    .map(|t| finale_scores::texts::syllables(t))
                    .unwrap_or_default()
            });
            let i = (assign.syll as usize).saturating_sub(1);
            let Some(syllable) = syllables.get(i) else {
                self.lose("lyrics without their text");
                continue;
            };
            let after_hyphen = i > 0 && syllables[i - 1].hyphen_after;
            let verse = u8::try_from(assign.lyric_number.max(1)).unwrap_or(u8::MAX);
            if out.iter().any(|l| l.verse == verse) {
                self.lose("several lyric lines with one number");
                continue;
            }
            out.push(Lyric {
                verse,
                text: syllable.text.clone(),
                syllabic: Syllabic::after(after_hyphen, syllable.hyphen_after),
                extend: assign.wext != 0,
                label: None,
            });
        }
        out.sort_by_key(|l| l.verse);
        out
    }

    fn font_kind(&self, id: u32) -> FontKind {
        self.doc
            .font_name(id)
            .map_or(FontKind::Other, markings::font_kind)
    }

    /// The marks of an entry's visible articulations. Shape-drawn ones,
    /// and the arpeggio/trill-extension "copy" articulations, aren't
    /// recognized.
    fn articulations(&self, entnum: u32) -> Vec<Mark> {
        let Some(assigns) = self.doc.details.artic_assigns.get(&entnum) else {
            return Vec::new();
        };
        assigns
            .iter()
            .filter(|a| !a.hide)
            .filter_map(|a| self.doc.others.artic_defs.get(&a.artic_def))
            .filter(|def| {
                if def.main_is_shape {
                    self.lose("unrecognized articulation symbols");
                }
                !def.main_is_shape
            })
            .flat_map(|def| {
                let font = self.font_kind(def.font_main);
                if def.copy_mode {
                    return match markings::copy_mark(def.char_main, font) {
                        Some(CopyMark::Arpeggio(a)) => vec![Mark::Arpeggio(a)],
                        Some(CopyMark::TrillExtension) => vec![Mark::Ornament(Ornament::WavyLine)],
                        None => {
                            self.lose("unrecognized arpeggios and trill extensions");
                            Vec::new()
                        }
                    };
                }
                let marks = markings::articulation_marks(def.char_main, font);
                if marks.is_empty() {
                    self.lose("unrecognized articulation symbols");
                }
                marks
            })
            .collect()
    }

    /// An expression's text split into runs by font.
    fn expression_runs(&self, text: &str) -> Vec<TextRun> {
        enigma_string::font_runs(text)
            .into_iter()
            .map(|(font, text)| TextRun {
                font: match font {
                    Some(FontRef::Id(id)) => self.font_kind(id),
                    Some(FontRef::Name(name)) => markings::font_kind(&name),
                    None => FontKind::Other,
                },
                text,
            })
            .collect()
    }

    /// Dynamics from text expressions assigned to this staff, on the note
    /// at (or else the first note after) their position in the measure.
    /// A dynamic with no note to go on (only rests after it) is dropped.
    fn apply_dynamics(&self, staff: StaffPosition, measures: &mut [Measure], layout: &PartLayout) {
        for (index, measure) in measures.iter_mut().enumerate() {
            let Some(assigns) = self.doc.others.meas_expr_assigns.get(&measure.number) else {
                continue;
            };
            for assign in assigns {
                if !shown(assign) || !staff.matches(assign.staff_assign) {
                    continue;
                }
                let Some(text) = self.doc.text_expression(assign.text_expr_id) else {
                    continue;
                };
                // Rehearsal, tempo and navigation marks are read for the
                // whole score in `measure_directions`.
                if self.rehearsal_style(assign.text_expr_id).is_some() {
                    continue;
                }
                let runs = self.expression_runs(text);
                let Some(dynamic) = markings::dynamic(&runs) else {
                    let directive =
                        markings::tempo(&runs).is_some() || markings::navigation(&runs).is_some();
                    let plain = enigma_string::plain_text(text);
                    if !directive && !plain.trim().is_empty() {
                        measure.directions.push(Direction {
                            staff: 0,
                            position: assign.horz_edu_off.max(0) as f64 / EDU_PER_QUARTER,
                            text: plain.trim().to_string(),
                            placement: Side::Above,
                        });
                    }
                    continue;
                };
                let position = assign.horz_edu_off as f64;
                let target = layout.note_at_or_after(index, position, assign.layer);
                match target.and_then(|p| note_mut(measure, p)) {
                    Some(note) => {
                        note.dynamic.get_or_insert(dynamic);
                    }
                    None => self.lose("dynamics with no note after them"),
                }
            }
        }
    }

    /// Sorts each measure's directions by position (expressions come in
    /// assignment order).
    fn sort_directions(measures: &mut [Measure]) {
        for m in measures {
            m.directions
                .sort_by(|a, b| a.position.total_cmp(&b.position));
        }
    }

    /// Slurs, hairpins and trills (smart shapes) on this staff.
    fn apply_smart_shapes(&self, staff: u32, measures: &mut [Measure], layout: &PartLayout) {
        for shape in &self.doc.others.smart_shapes {
            if shape.hidden {
                continue;
            }
            let kind = shape.shape_type.as_deref().unwrap_or("slurDown");
            let slur = kind.to_ascii_lowercase().contains("slur");
            if let Some(ornaments) = trill_ornaments(kind) {
                self.apply_trill(shape, staff, ornaments, measures, layout);
                continue;
            }
            if let Some(line) = line_kind(kind) {
                self.apply_line(shape, staff, line, measures, layout);
                continue;
            }
            let wedge = match kind {
                "cresc" => Some(Wedge::CrescendoStart),
                "decresc" => Some(Wedge::DiminuendoStart),
                _ => None,
            };
            let starts_here = shape
                .start_term_seg
                .and_then(|s| s.end_pt)
                .is_some_and(|p| p.inst == staff);
            if !slur && wedge.is_none() {
                if starts_here && let Some(loss) = other_shape_loss(kind) {
                    self.lose(loss);
                }
                continue;
            }
            let (Some(start), Some(end)) = (
                shape.start_term_seg.and_then(|s| s.end_pt),
                shape.end_term_seg.and_then(|s| s.end_pt),
            ) else {
                continue;
            };
            if start.inst != staff || end.inst != staff {
                if starts_here {
                    self.lose("slurs and hairpins between staves");
                }
                continue;
            }
            let (from, to) = if shape.entry_based {
                let (first, last) = (start.entry_num, end.entry_num);
                // A slur from an entry to itself is a laissez-vibrer or
                // tie-end stand-in, not a slur.
                if first == last {
                    continue;
                }
                (layout.by_entry(first), layout.by_entry(last))
            } else {
                let at = |p: &EndPt| (layout.measure_index(p.meas), p.edu as f64);
                let ((Some(m1), e1), (Some(m2), e2)) = (at(&start), at(&end)) else {
                    continue;
                };
                if (m1, e1) == (m2, e2) {
                    continue;
                }
                if slur {
                    (layout.nearest_note(m1, e1), layout.nearest_note(m2, e2))
                } else {
                    (
                        layout.note_at_or_after(m1, e1, 0),
                        layout.last_note_until(m2, e2),
                    )
                }
            };
            let (Some(from), Some(to)) = (from, to) else {
                continue;
            };
            // Backwards shapes are invalid in Finale too.
            if (from.measure, from.start) >= (to.measure, to.start) {
                continue;
            }
            // musxdom's test for a tie stand-in: a plain slur whose ends
            // are level (a drawn slur arcs between differing heights).
            let plain_slur = matches!(kind, "slurAuto" | "slurUp" | "slurDown");
            let height = |segment: Option<finale_scores::others::TermSeg>| {
                segment.and_then(|s| s.end_pt_adj).map_or(0, |a| a.y)
            };
            let level = (height(shape.start_term_seg) - height(shape.end_term_seg)).abs() < 6;
            if slur
                && plain_slur
                && level
                && !shape.entry_based
                && !layout.follows_directly(measures, from, to)
                && arpeggiated_tie(measures, from, to)
            {
                continue;
            }
            if slur {
                if let Some(note) = note_mut(&mut measures[from.measure], from) {
                    note.slur = Slur::from_flags(true, note.slur.stops());
                    // dashSlurUp, dashContourSlurAuto, ...
                    if kind.starts_with("dash") {
                        note.slur_style = LineStyle::Dashed;
                    }
                }
                if let Some(note) = note_mut(&mut measures[to.measure], to) {
                    note.slur = Slur::from_flags(note.slur.starts(), true);
                }
            } else if let Some(wedge) = wedge {
                // A note carries one hairpin marker: a hairpin starting
                // where another ends wins over that one's stop.
                if let Some(note) = note_mut(&mut measures[from.measure], from) {
                    note.wedge = Some(wedge);
                }
                if let Some(note) = note_mut(&mut measures[to.measure], to) {
                    note.wedge.get_or_insert(Wedge::Stop);
                }
            }
        }
    }

    /// A line smart shape (ottava, glissando, plain line) on this staff:
    /// a start on the note it begins at, a stop on the one it ends at.
    fn apply_line(
        &self,
        shape: &finale_scores::others::SmartShape,
        staff: u32,
        kind: SpannerKind,
        measures: &mut [Measure],
        layout: &PartLayout,
    ) {
        let (Some(start), Some(end)) = (
            shape.start_term_seg.and_then(|s| s.end_pt),
            shape.end_term_seg.and_then(|s| s.end_pt),
        ) else {
            return;
        };
        if start.inst != staff {
            return;
        }
        let name = Feature::Spanner(SpannerType::of(&kind)).loss_name();
        if end.inst != staff {
            self.lose(name);
            return;
        }
        let (from, to) = if shape.entry_based {
            (
                layout.by_entry(start.entry_num),
                layout.by_entry(end.entry_num),
            )
        } else {
            let at = |p: &EndPt| (layout.measure_index(p.meas), p.edu as f64);
            let ((Some(m1), e1), (Some(m2), e2)) = (at(&start), at(&end)) else {
                self.lose(name);
                return;
            };
            (
                layout.note_at_or_after(m1, e1, 0),
                layout.last_note_until(m2, e2),
            )
        };
        let (Some(from), Some(to)) = (from, to) else {
            self.lose(name);
            return;
        };
        if (from.measure, from.start) > (to.measure, to.start) {
            return;
        }
        if let Some(note) = note_mut(&mut measures[from.measure], from) {
            note.spanners.push(Spanner::start(kind.clone()));
        }
        if let Some(note) = note_mut(&mut measures[to.measure], to) {
            note.spanners.push(Spanner::stop(kind));
        }
    }

    /// A trill smart shape starting on this staff: its ornaments on the
    /// note it starts at (the model doesn't track where a wavy line ends).
    fn apply_trill(
        &self,
        shape: &finale_scores::others::SmartShape,
        staff: u32,
        ornaments: &[Ornament],
        measures: &mut [Measure],
        layout: &PartLayout,
    ) {
        let Some(start) = shape.start_term_seg.and_then(|s| s.end_pt) else {
            return;
        };
        if start.inst != staff {
            return;
        }
        let at = if shape.entry_based {
            layout.by_entry(start.entry_num)
        } else {
            layout
                .measure_index(start.meas)
                .and_then(|m| layout.note_at_or_after(m, start.edu as f64, 0))
        };
        let Some(note) = at.and_then(|at| note_mut(&mut measures[at.measure], at)) else {
            self.lose("trill lines with no note to start on");
            return;
        };
        for ornament in ornaments {
            if !note.ornaments.contains(ornament) {
                note.ornaments.push(ornament.clone());
            }
        }
    }
}

/// The ornaments a trill smart shape puts on its first note: `trill` is
/// "tr" with a wavy line, `trillExt` the wavy line alone.
fn trill_ornaments(kind: &str) -> Option<&'static [Ornament]> {
    match kind {
        "trill" => Some(&[Ornament::TrillMark, Ornament::WavyLine]),
        "trillExt" => Some(&[Ornament::WavyLine]),
        _ => None,
    }
}

/// What a line smart shape is, by its `shapeType`: octave lines,
/// glissandos (`tabSlide` straight), and plain lines; `None` for others.
fn line_kind(kind: &str) -> Option<SpannerKind> {
    let line = |style| SpannerKind::Line { style, text: None };
    Some(match kind {
        "octaveUp" => SpannerKind::Ottava(1),
        "octaveDown" => SpannerKind::Ottava(-1),
        "twoOctaveUp" => SpannerKind::Ottava(2),
        "twoOctaveDown" => SpannerKind::Ottava(-2),
        "glissando" => SpannerKind::Glissando { wavy: true },
        "tabSlide" => SpannerKind::Glissando { wavy: false },
        k if k.starts_with("dashLine") => line(LineStyle::Dashed),
        k if k.starts_with("solidLine") || k == "smartLine" => line(LineStyle::Solid),
        _ => return None,
    })
}

/// Whether an expression assignment is shown in the score.
fn shown(assign: &finale_scores::others::MeasExprAssign) -> bool {
    !assign.hidden && assign.show_staff_list.as_deref() != Some("partOnly")
}

/// What every staff of a measure shares from its text expressions.
struct Directions {
    tempo: Option<Tempo>,
    navigation: Vec<Navigation>,
    rehearsal_mark: Option<String>,
}

/// A rehearsal mark's label: its text, or for an automatic one (an
/// `^rehearsal()` insert) the `count`th label of its style: letters (A..Z,
/// AA..), numbers, letters with numbers (A..Z, A1..), or the measure
/// number.
fn rehearsal_label(text: &str, style: &str, count: u32, measure: u32) -> String {
    if !text.contains("^rehearsal(") {
        return enigma_string::plain_text(text);
    }
    let letters = |n: u32, lower: bool| {
        let i = (n - 1) % 26;
        let letter = (if lower { b'a' } else { b'A' } + i as u8) as char;
        (letter, (n - 1) / 26)
    };
    match style {
        "numbers" => count.to_string(),
        "measNum" => measure.to_string(),
        "letNum" | "letNumLc" => {
            let (letter, round) = letters(count, style == "letNumLc");
            if round == 0 {
                letter.to_string()
            } else {
                format!("{letter}{round}")
            }
        }
        _ => {
            let (letter, round) = letters(count, style == "lettersLc");
            letter.to_string().repeat(round as usize + 1)
        }
    }
}

/// A smart shape that is neither a slur nor a hairpin, by its
/// `shapeType`, as a loss name.
/// `None` for lyric hyphens and word extensions, which the lyrics carry.
fn other_shape_loss(kind: &str) -> Option<&'static str> {
    let kind = kind.to_ascii_lowercase();
    Some(if kind.contains("bend") {
        "bends"
    } else if kind.contains("hyphen") || kind.contains("wordext") {
        return None;
    } else {
        "lines"
    })
}

/// Where an event ended up in its measure.
#[derive(Clone, Copy)]
struct Placement {
    voice: usize,
    event: usize,
    layer: u32,
    /// EDU into the measure.
    start: f64,
    entnum: u32,
}

/// A note (or chord) located in a part.
#[derive(Clone, Copy)]
struct Located {
    measure: usize,
    voice: usize,
    event: usize,
    layer: u32,
    start: f64,
    grace: bool,
}

/// Where a part's notes are, for attaching markings by entry or position.
struct PartLayout {
    /// Each measure's notes, in no particular order.
    notes: Vec<Vec<Located>>,
    measure_indices: HashMap<u32, usize>,
    entries: HashMap<u32, Located>,
    /// Each measure's length in EDU.
    lengths: Vec<f64>,
}

/// How far (EDU) a beat-attached slur end may be from its note: a quarter
/// of a beat, as denigma allows.
const SLUR_SNAP: f64 = 256.0;

impl PartLayout {
    fn new(measures: &[Measure], placements: Vec<Vec<Placement>>, lengths: Vec<f64>) -> Self {
        let mut entries = HashMap::new();
        let notes = placements
            .into_iter()
            .enumerate()
            .map(|(measure, placed)| {
                placed
                    .into_iter()
                    .filter_map(|p| {
                        let event = &measures[measure].voices[p.voice].events[p.event];
                        let grace = match event {
                            Event::Note(n) => n.grace,
                            Event::Chord(notes) => notes.first().is_some_and(|n| n.grace),
                            Event::Rest(_) => return None,
                        };
                        let located = Located {
                            measure,
                            voice: p.voice,
                            event: p.event,
                            layer: p.layer,
                            start: p.start,
                            grace,
                        };
                        entries.insert(p.entnum, located);
                        Some(located)
                    })
                    .collect()
            })
            .collect();
        Self {
            notes,
            measure_indices: measures
                .iter()
                .enumerate()
                .map(|(i, m)| (m.number, i))
                .collect(),
            entries,
            lengths,
        }
    }

    /// Whether `to` starts right as `from` ends, in the same voice. A slur
    /// between those isn't a tie stand-in: Finale would draw a real tie.
    fn follows_directly(&self, measures: &[Measure], from: Located, to: Located) -> bool {
        let voice = &measures[from.measure].voices[from.voice];
        let end =
            from.start + voice.events[from.event].duration().quarter_length() * EDU_PER_QUARTER;
        if to.measure == from.measure {
            to.voice == from.voice && (to.start - end).abs() < 0.5
        } else {
            to.measure == from.measure + 1
                && to.start < 0.5
                && (self.lengths[from.measure] - end).abs() < 0.5
                && measures[to.measure].voices[to.voice].number == voice.number
        }
    }

    fn by_entry(&self, entnum: u32) -> Option<Located> {
        self.entries.get(&entnum).copied()
    }

    fn measure_index(&self, number: u32) -> Option<usize> {
        self.measure_indices.get(&number).copied()
    }

    /// The measure's (non-grace) notes, optionally in one layer (0: any).
    fn timed(&self, measure: usize, layer: u32) -> impl Iterator<Item = &Located> {
        self.notes
            .get(measure)
            .into_iter()
            .flatten()
            .filter(move |n| !n.grace && (layer == 0 || n.layer == layer))
    }

    /// The note at `position`, preferring lower layers, or else the first
    /// one after it in the measure.
    fn note_at_or_after(&self, measure: usize, position: f64, layer: u32) -> Option<Located> {
        let exact = self
            .timed(measure, layer)
            .filter(|n| (n.start - position).abs() < 0.5)
            .min_by_key(|n| n.layer);
        exact
            .or_else(|| {
                self.timed(measure, layer)
                    .filter(|n| n.start > position)
                    .min_by(|a, b| a.start.total_cmp(&b.start).then(a.layer.cmp(&b.layer)))
            })
            .copied()
    }

    /// The note closest to `position`, if it's within [`SLUR_SNAP`].
    fn nearest_note(&self, measure: usize, position: f64) -> Option<Located> {
        self.timed(measure, 0)
            .filter(|n| (n.start - position).abs() <= SLUR_SNAP)
            .min_by(|a, b| {
                (a.start - position)
                    .abs()
                    .total_cmp(&(b.start - position).abs())
                    .then(a.layer.cmp(&b.layer))
            })
            .copied()
    }

    /// The last note starting at or before `position`; at a measure's start
    /// (a hairpin ending on the barline), the previous measure's last note.
    fn last_note_until(&self, measure: usize, position: f64) -> Option<Located> {
        let last = |measure: usize, limit: f64| {
            self.timed(measure, 0)
                .filter(|n| n.start <= limit + 0.5)
                .max_by(|a, b| a.start.total_cmp(&b.start).then(b.layer.cmp(&a.layer)))
                .copied()
        };
        let found = if position > 0.5 {
            last(measure, position)
        } else {
            None
        };
        found.or_else(|| last(measure.checked_sub(1)?, f64::INFINITY))
    }
}

/// The staff a part is, for matching expression assignments: `-1` is the
/// top staff, `-2` the bottom one.
#[derive(Clone, Copy)]
struct StaffPosition {
    staff: u32,
    top: bool,
    bottom: bool,
}

impl StaffPosition {
    fn matches(&self, assign: i64) -> bool {
        assign == self.staff as i64 || (assign == -1 && self.top) || (assign == -2 && self.bottom)
    }
}

/// Finale's "arpeggiated tie": a beat-attached slur from a lone,
/// untied note to a later chord holding the same pitch (each note of a
/// rolled chord held into it) is a tie. Ties the notes and returns true if
/// the slur is one.
fn arpeggiated_tie(measures: &mut [Measure], from: Located, to: Located) -> bool {
    let start = match &measures[from.measure].voices[from.voice].events[from.event] {
        Event::Note(note) if !matches!(note.tie, Tie::Start | Tie::StartStop) => note.pitch,
        _ => return false,
    };
    let target = match &mut measures[to.measure].voices[to.voice].events[to.event] {
        Event::Note(note) if note.pitch == start => note,
        Event::Chord(notes) => match notes.iter_mut().find(|n| n.pitch == start) {
            Some(note) => note,
            None => return false,
        },
        _ => return false,
    };
    target.tie = with_tie(target.tie, false, true);
    if let Some(note) = note_mut(&mut measures[from.measure], from) {
        note.tie = with_tie(note.tie, true, false);
    }
    true
}

/// `tie` with a start and/or stop added.
fn with_tie(tie: Tie, start: bool, stop: bool) -> Tie {
    let starts = start || matches!(tie, Tie::Start | Tie::StartStop);
    let stops = stop || matches!(tie, Tie::Stop | Tie::StartStop);
    match (starts, stops) {
        (true, true) => Tie::StartStop,
        (true, false) => Tie::Start,
        (false, true) => Tie::Stop,
        (false, false) => Tie::None,
    }
}

/// An event's note that carries markings (a chord's first).
fn first_note_mut(event: &mut Event) -> Option<&mut Note> {
    match event {
        Event::Note(note) => Some(note),
        Event::Chord(notes) => notes.first_mut(),
        Event::Rest(_) => None,
    }
}

fn note_mut(measure: &mut Measure, at: Located) -> Option<&mut Note> {
    first_note_mut(measure.voices.get_mut(at.voice)?.events.get_mut(at.event)?)
}

/// One voice of a layer while its entries are converted, with the tuplets
/// in effect (outermost first).
struct LayerVoice {
    events: Vec<Event>,
    /// Each event's start (EDU into the measure) and entry number.
    placed: Vec<(f64, u32)>,
    tuplets: Vec<ActiveTuplet>,
    /// EDU since the start of the measure.
    elapsed: f64,
    /// The measure's length in EDU.
    length: f64,
}

struct ActiveTuplet {
    ratio: Tuplet,
    /// Symbolic EDU (scaled by any tuplets nested inside) still to come.
    remaining: f64,
}

impl LayerVoice {
    fn new(length: f64) -> Self {
        Self {
            events: Vec::new(),
            placed: Vec::new(),
            tuplets: Vec::new(),
            elapsed: 0.0,
            length,
        }
    }

    fn is_past_end(&self) -> bool {
        self.elapsed >= self.length - 0.5
    }

    /// Moves past an entry of `dura` symbolic EDU.
    fn advance(&mut self, dura: f64) {
        let actual = self.tuplets.iter().fold(dura, |length, t| {
            length * t.ratio.normal as f64 / t.ratio.actual as f64
        });
        self.elapsed += actual;
        self.consume(dura);
    }

    /// Opens the tuplets an entry starts. Nested ones are pushed outermost
    /// (longest reference duration) first.
    fn start_tuplets(&mut self, defs: &[TupletDef]) {
        let mut defs = defs.to_vec();
        defs.sort_by_key(|d| std::cmp::Reverse(d.ref_num * d.ref_dur));
        for def in defs {
            let span = def.symbolic_num * def.symbolic_dur;
            let Some(ratio) = convert::tuplet(&def) else {
                continue;
            };
            self.tuplets.push(ActiveTuplet {
                ratio,
                remaining: span as f64,
            });
        }
    }

    fn tuplet(&self) -> Option<Tuplet> {
        self.tuplets
            .iter()
            .try_fold(None, |outer, t| {
                convert::combine_tuplets(outer, t.ratio).map(Some)
            })
            .flatten()
    }

    /// Counts an entry's symbolic duration against each open tuplet: an
    /// outer tuplet sees it shortened by every tuplet nested inside.
    fn consume(&mut self, dura: f64) {
        let mut length = dura;
        for tuplet in self.tuplets.iter_mut().rev() {
            tuplet.remaining -= length;
            length *= tuplet.ratio.normal as f64 / tuplet.ratio.actual as f64;
        }
        self.tuplets.retain(|t| t.remaining > 0.5);
    }
}

/// `current` if it differs from the previous measure's value (or this is
/// the first measure), following the model's only-on-change convention.
fn changed<T: PartialEq + Copy>(
    current: Option<T>,
    previous: Option<T>,
    index: usize,
) -> Option<T> {
    current.filter(|c| index == 0 || previous != Some(*c))
}

/// How a staff's concert pitches are written in one measure.
#[derive(Clone, Copy)]
struct Spelling {
    /// The instrument's written-to-sounding interval.
    transposition: Option<Transposition>,
    /// Letter steps the written key was respelled by when Finale simplified
    /// it (E-flat major rather than D-sharp major): -1, 0 or 1.
    respell: i32,
}

impl Spelling {
    fn written(&self, concert: Pitch) -> Pitch {
        let written = self.transposition.map_or(concert, |t| t.written(concert));
        if self.respell == 0 {
            written
        } else {
            written.transposed(self.respell, 0)
        }
    }
}

/// A full-measure rest for a staff with no music in a measure of `edu`.
fn measure_rest(edu: i64) -> Duration {
    let fallback = TimeSignature::default();
    let quarters = if edu > 0 {
        edu as f64 / EDU_PER_QUARTER
    } else {
        fallback.beats as f64 * 4.0 / fallback.beat_type as f64
    };
    Duration::from_quarter_length_quantized(quarters)
}
