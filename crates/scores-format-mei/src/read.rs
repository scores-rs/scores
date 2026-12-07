//! The MEI document model to [`Score`].
//!
//! The document is walked in order through a small state machine: markings
//! written the way this plugin writes them (right before their event, or
//! nested in it) wait for the next event, while real MEI control events
//! are resolved against the measure's `xml:id`s and beats once the whole
//! `<measure>` has been read.

use crate::convert::{
    accid_ges_is_lost, accid_ges_to_alter, attr_to_mode, attr_to_tie, clef_loss, clef_with_dis,
    code_to_articulation, code_to_technical, dur_fraction, dur_loss, dur_to_note_value,
    form_to_wedge, generic_kind_to_ornament, mode_is_lost, pname_to_step, rend_to_barline_type,
    repeat_mark_to_navigation, shape_line_to_clef, text_to_dynamic, type_to_navigation,
};
use mei_scores::Mei;
use mei_scores::att;
use mei_scores::cmn::{Hairpin, MeasureElement};
use mei_scores::data::{
    BarRendition, ClefShape, Grace, KeySig, OrnamentForm, Place, RepeatMarkFunc,
};
use mei_scores::shared::{
    ChordElement, ControlElement, KeySigElement, LayerElement, Mdiv, MeterSig, NoteElement,
    ScoreDef, SectionElement, StaffDef, StaffElement, StaffGrp, StaffGrpElement,
};
use scores_core::{
    Articulation, Barline, BarlineType, Beam, ChordSymbol, Clef, ClefChange, Direction, Duration,
    Dynamic, Ending, Event, Instrument, KeySignature, LossReport, Measure, MeasureAttributes,
    Navigation, Note, Ornament, Part, Pitch, Placement, Rest, Result, Score, ScoresError,
    Technical, TimeSignature, Transposition, Tuplet, Voice, Wedge,
};
use std::collections::HashMap;

pub fn read(data: &[u8], losses: &mut LossReport) -> Result<Score> {
    let mei = Mei::from_bytes(data).map_err(|e| ScoresError::Parse(e.to_string()))?;

    let mut scores = Vec::new();
    collect_scores(&mei.music.body.mdivs, &mut scores);
    // Each `<score>` is a piece of its own, read afresh.
    let mut pieces = Vec::new();
    for score in scores {
        let mut state = ReadState::default();
        state.score(score);
        let parts = state.finish();
        losses.merge(&state.losses);
        if !parts.is_empty() {
            pieces.push(parts);
        }
    }
    // What `mei_scores` doesn't model at all is only in the XML itself.
    if let Ok(text) = std::str::from_utf8(data) {
        crate::scan::unread_elements(text, losses);
    }

    let mut pieces = pieces.into_iter().map(|parts| Score {
        parts,
        ..Score::default()
    });
    let Some(mut score) = pieces.next() else {
        return Err(ScoresError::Parse(
            "MEI document has no staves with musical content".into(),
        ));
    };
    score.pieces = pieces.collect();
    if let Some(head) = &mei.head {
        score.title.clone_from(&head.file_desc.title_stmt.title);
        score
            .composer
            .clone_from(&head.file_desc.title_stmt.composer);
    }
    Ok(score)
}

/// Every `<score>` in `mdivs`, nested divisions included, in order.
fn collect_scores<'a>(mdivs: &'a [Mdiv], out: &mut Vec<&'a mei_scores::shared::Score>) {
    for mdiv in mdivs {
        out.extend(&mdiv.score);
        collect_scores(&mdiv.mdivs, out);
    }
}

/// The staves of the parts a `<staffGrp>` holds, by `@n`: one part per
/// `<staffDef>`, except that a nested group that [`one_part`] accepts is
/// a single multi-staff part.
fn staff_groups(group: &StaffGrp, out: &mut Vec<Vec<u32>>) {
    for element in &group.content {
        match element {
            StaffGrpElement::StaffDef(def) => out.extend(def.n.map(|n| vec![n])),
            StaffGrpElement::StaffGrp(inner) => match one_part(inner) {
                Some(staves) => out.push(staves),
                None => staff_groups(inner, out),
            },
        }
    }
}

/// The staves of a nested `<staffGrp>` that is one instrument's: two or
/// more `<staffDef>`s and nothing else, all with the same `@label` (as
/// this plugin writes a multi-staff part), or two without one (a grand
/// staff; larger unlabeled groups are taken for sections of several
/// instruments).
fn one_part(group: &StaffGrp) -> Option<Vec<u32>> {
    let defs = group
        .content
        .iter()
        .map(|element| match element {
            StaffGrpElement::StaffDef(def) => Some(def),
            StaffGrpElement::StaffGrp(_) => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let label = &defs.first()?.label;
    if defs.len() < 2
        || defs.iter().any(|def| def.label != *label)
        || (label.is_none() && defs.len() > 2)
    {
        return None;
    }
    defs.iter().map(|def| def.n).collect()
}

/// One part on `staves` (each read as a part of its own, top first): the
/// first one's names, instrument, signatures and barlines, joined by the
/// others' voices, clefs, clef changes and directions on their staves.
/// Voice numbers stay as they are unless they clash with an upper
/// staff's, as when every staff numbers its layers from 1.
fn join_staves(staves: Vec<Part>) -> Part {
    let mut staves = staves.into_iter();
    let mut joined = staves.next().unwrap_or_default();
    let numbers = |part: &Part| -> Vec<u8> {
        part.measures
            .iter()
            .flat_map(|m| &m.voices)
            .map(|v| v.number)
            .collect()
    };
    let mut used = numbers(&joined);
    for (index, part) in staves.enumerate() {
        let staff = index as u8 + 1;
        joined.staves = staff + 1;
        let own = numbers(&part);
        let offset = if own.iter().any(|n| used.contains(n)) {
            used.iter().copied().max().unwrap_or(0)
        } else {
            0
        };
        used.extend(own.iter().map(|n| n.saturating_add(offset)));
        for (into, measure) in joined.measures.iter_mut().zip(part.measures) {
            into.attributes.set_clef(staff, measure.attributes.clef);
            into.voices
                .extend(measure.voices.into_iter().map(|v| Voice {
                    number: v.number.saturating_add(offset),
                    staff,
                    ..v
                }));
            into.clef_changes.extend(
                measure
                    .clef_changes
                    .into_iter()
                    .map(|c| ClefChange { staff, ..c }),
            );
            into.clef_changes
                .sort_by(|a, b| a.position.total_cmp(&b.position));
            into.directions.extend(
                measure
                    .directions
                    .into_iter()
                    .map(|d| Direction { staff, ..d }),
            );
            into.directions
                .sort_by(|a, b| a.position.total_cmp(&b.position));
        }
    }
    joined
}

/// Marks the notes of a `<beam>`'s events: the first begins the group,
/// the last ends it. A group of one note isn't beamed.
fn mark_beam(events: &mut [Event]) {
    let mut notes: Vec<&mut Note> = events
        .iter_mut()
        .filter_map(|e| e.notes_mut().first_mut())
        .collect();
    let count = notes.len();
    if count < 2 {
        return;
    }
    for (index, note) in notes.iter_mut().enumerate() {
        note.beam = Some(if index == 0 {
            Beam::Begin
        } else if index == count - 1 {
            Beam::End
        } else {
            Beam::Continue
        });
    }
}

/// `@artic` codes as articulations and the technical marks among them.
fn artic_marks(codes: &[String]) -> (Vec<Articulation>, Vec<Technical>) {
    let mut articulations = Vec::new();
    let mut technical = Vec::new();
    for code in codes {
        match code_to_technical(code) {
            Some(mark) => technical.push(mark),
            None => articulations.push(code_to_articulation(code)),
        }
    }
    (articulations, technical)
}

/// A clef from its MEI attributes, noting what doesn't fit the model.
fn read_clef(
    shape: &ClefShape,
    line: i8,
    dis: Option<u8>,
    dis_place: Option<&Place>,
    losses: &mut LossReport,
) -> Clef {
    if let Some(lost) = clef_loss(shape, line) {
        losses.note(lost);
    }
    let clef = clef_with_dis(shape_line_to_clef(shape, line), dis, dis_place);
    let wanted = match (dis, dis_place) {
        (Some(15), Some(Place::Below)) => -2,
        (Some(8), Some(Place::Below)) => -1,
        (Some(8), Some(Place::Above)) => 1,
        (Some(15), Some(Place::Above)) => 2,
        (None, _) => 0,
        // An octave mark of another size, or without a place.
        _ => i8::MAX,
    };
    if clef.octave_change() != wanted {
        losses.note("clef octave marks");
    }
    clef
}

/// The loss name for a marking that found nothing to attach to.
fn control_loss(control: &Control) -> &'static str {
    match control {
        Control::Dynamic(_) => "dynamics",
        Control::Wedge(_) => "hairpins",
        Control::ChordSymbol(_) => "chord symbols",
        Control::Fermata => "fermatas",
        Control::Ornament(_) => "ornaments",
        Control::Direction(_) => "text directions",
        Control::HairpinEnd { .. } => "hairpin ends past the barline",
    }
}

fn key_signature(
    sig: KeySig,
    mode: Option<&mei_scores::data::Mode>,
    losses: &mut LossReport,
) -> KeySignature {
    if mode.is_some_and(mode_is_lost) {
        losses.note("church modes, read as major");
    }
    KeySignature {
        fifths: sig.fifths,
        mode: mode.map(attr_to_mode).unwrap_or(scores_core::Mode::Major),
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
struct StaffState {
    clef: Option<Clef>,
    key: Option<KeySignature>,
    time: Option<TimeSignature>,
}

/// A `<note>`/`<rest>` currently open (between its start and end tag, if it
/// has marking children) or just parsed (if self-closing).
struct PendingNote {
    id: Option<String>,
    pitch: Pitch,
    duration: Duration,
    tie: scores_core::Tie,
    grace: bool,
    grace_slash: bool,
    fermata: bool,
    articulations: Vec<Articulation>,
    technical: Vec<Technical>,
    ornaments: Vec<Ornament>,
}

/// A `<chord>` being accumulated. Markings on the `<chord>` itself (rather
/// than on one of its notes) end up on the first note, like the model's
/// chord-level dynamics and chord symbols.
struct ChordAccum {
    id: Option<String>,
    dur: u32,
    dots: u8,
    grace: bool,
    grace_slash: bool,
    fermata: bool,
    articulations: Vec<Articulation>,
    technical: Vec<Technical>,
    ornaments: Vec<Ornament>,
    notes: Vec<Note>,
}

/// Where a `<note>`/`<rest>`/`<chord>` ended up in the current measure, so
/// real-MEI control events (`@startid`/`@tstamp`) can be resolved against it
/// once the whole `<measure>` is read.
#[derive(Clone, Copy)]
struct EventLoc {
    staff: u32,
    voice_index: usize,
    event_index: usize,
    /// A specific note within a chord (the chord's own id leaves this unset).
    note_index: Option<usize>,
    /// Its onset, in quarter notes from the measure's start.
    position: f64,
}

#[derive(Clone)]
enum ControlTarget {
    Id(String),
    Tstamp {
        staff: u32,
        tstamp: f64,
    },
    /// `@tstamp` on the staff of the event with this id.
    TstampBeside {
        id: String,
        tstamp: f64,
    },
}

/// A marking that attaches to an event: either one written the way this
/// plugin writes it (a sibling right before the event, or nested inside it)
/// or a real-MEI control event pointing at it.
enum Control {
    Dynamic(Dynamic),
    Wedge(Wedge),
    ChordSymbol(ChordSymbol),
    Fermata,
    Ornament(Ornament),
    /// A text direction, placed at its beat rather than on an event.
    Direction(String),
    /// A hairpin's end `measures` measures after the one it starts in, at
    /// beat `tstamp` of its `staff` (else the start's).
    HairpinEnd {
        measures: u32,
        tstamp: f64,
        staff: Option<u32>,
    },
}

#[derive(Clone, Copy, PartialEq)]
enum TextControl {
    Dynam,
    Harm,
    RepeatMark,
    Dir,
}

/// An `<ending>` currently open: it may wrap several measures, so it is only
/// applied (to its first measure, spanning all of them) once its end tag is
/// seen.
struct OpenEnding {
    numbers: Vec<u8>,
    open_end: bool,
    /// Each part's measure count when the ending began.
    start_lens: Vec<usize>,
}

#[derive(Default)]
pub(crate) struct ReadState {
    /// The staves of each part, from the first `<scoreDef>`.
    groups: Vec<Vec<u32>>,
    staff_defs: HashMap<u32, StaffState>,
    labels: HashMap<u32, String>,
    /// Each staff's first `@trans.semi`/`@trans.diat`; the model has one
    /// per part, so a later change is ignored.
    transpositions: HashMap<u32, Transposition>,

    /// Each staff's running clef, key and meter, as the MEI has them.
    staff_state: HashMap<u32, StaffState>,
    /// Each staff's at the end of its last measure, as the model has them
    /// (a clef at a layer's very end only counts from the next measure).
    model_state: HashMap<u32, StaffState>,
    /// One part per staff, joined into [`ReadState::groups`] at the end.
    parts: Vec<Part>,

    current_measure_number: u32,
    current_barline: Barline,
    current_navigation: Vec<Navigation>,
    current_ending: Option<OpenEnding>,
    /// Set by `right="rptboth"`: the next measure starts a repeat.
    repeat_start_next: bool,

    current_staff_n: Option<u32>,
    current_layer_n: Option<u8>,
    current_events: Vec<Event>,
    current_voices: Vec<Voice>,
    /// The current staff's clef changes partway through the measure.
    current_clef_changes: Vec<ClefChange>,
    /// A clef after the last event of a layer: the next measure's.
    trailing_clef: Option<Clef>,
    /// The current staff's directions written in its layers.
    current_directions: Vec<Direction>,
    /// How deep in `<beam>`s the layer is.
    beam_depth: usize,
    /// Measures read so far, to place hairpin ends in later measures.
    measure_seq: u32,
    /// Hairpin ends in later measures: measure, staff and beat.
    later_hairpin_ends: Vec<(u32, u32, f64)>,
    /// Staves (parts) that received a measure this `<measure>` element, so
    /// navigation and control events (written after all staves) can be
    /// attached to exactly those parts' just-pushed measure once the whole
    /// element is known.
    staves_this_measure: Vec<u32>,

    /// Time position within the current layer, in quarter notes.
    layer_cursor: f64,
    measure_ids: HashMap<String, EventLoc>,
    measure_onsets: Vec<(EventLoc, f64)>,
    deferred_controls: Vec<(ControlTarget, Control)>,

    pending_note: Option<PendingNote>,
    pending_rest: Option<(Option<String>, Duration, bool)>,
    pending_dynamic: Option<Dynamic>,
    pending_wedge: Option<Wedge>,
    pending_chord_symbol: Option<ChordSymbol>,

    chord_accum: Option<ChordAccum>,
    tuplet_stack: Vec<Tuplet>,

    losses: LossReport,
}

/// `@startid` (`#id`) wins over `@tstamp`; neither means the element is
/// positioned the way this plugin writes it (see crate docs).
fn control_target(control: &att::ControlEvent) -> Option<ControlTarget> {
    if let Some(id) = control.start_id() {
        return Some(ControlTarget::Id(id.to_string()));
    }
    let tstamp = control.tstamp?;
    let staff = control.staff.first().copied().unwrap_or(1);
    Some(ControlTarget::Tstamp { staff, tstamp })
}

impl ReadState {
    fn ensure_part(&mut self, n: u32) {
        while (self.parts.len() as u32) < n {
            let index = self.parts.len() as u32 + 1;
            self.parts.push(Part {
                capo: 0,
                tuning: Vec::new(),
                staves: 1,
                short_name: None,
                id: format!("P{index}"),
                name: self.labels.get(&index).cloned(),
                measures: Vec::new(),
                instrument: Instrument {
                    transposition: self.transpositions.get(&index).copied().unwrap_or_default(),
                    ..Default::default()
                },
            });
        }
    }

    fn score(&mut self, score: &mei_scores::shared::Score) {
        if let Some(score_def) = &score.score_def {
            self.score_def(score_def);
        }
        for section in &score.sections {
            self.section(&section.content);
        }
    }

    /// The parts read, multi-staff ones joined; notes what was left over.
    fn finish(&mut self) -> Vec<Part> {
        // Markings after the last event have nothing to attach to.
        if self.pending_dynamic.is_some() {
            self.losses.note("dynamics");
        }
        if self.pending_wedge.is_some() {
            self.losses.note("hairpins");
        }
        if self.pending_chord_symbol.is_some() {
            self.losses.note("chord symbols");
        }
        self.losses.note_n(
            "hairpin ends past the barline",
            self.later_hairpin_ends.len(),
        );

        let mut staves: Vec<Option<Part>> = std::mem::take(&mut self.parts)
            .into_iter()
            .map(Some)
            .collect();
        let mut parts = Vec::new();
        for n in 1..=staves.len() as u32 {
            let group = self
                .groups
                .iter()
                .find(|group| group.contains(&n))
                .cloned()
                .unwrap_or_else(|| vec![n]);
            let members: Vec<Part> = group
                .iter()
                .filter_map(|&m| staves.get_mut((m as usize).checked_sub(1)?)?.take())
                .collect();
            if !members.is_empty() {
                parts.push(join_staves(members));
            }
        }
        for (index, part) in parts.iter_mut().enumerate() {
            part.id = format!("P{}", index + 1);
            // A measure with no layer on any staff still has a voice.
            for measure in part.measures.iter_mut().filter(|m| m.voices.is_empty()) {
                measure.voices.push(Voice {
                    staff: 0,
                    number: 1,
                    events: Vec::new(),
                });
            }
        }
        parts
    }

    fn score_def(&mut self, score_def: &ScoreDef) {
        if self.groups.is_empty() {
            staff_groups(&score_def.staff_grp, &mut self.groups);
        }
        for def in score_def.staff_grp.staff_defs() {
            self.staff_def(def);
        }
    }

    fn staff_def(&mut self, def: &StaffDef) {
        let Some(n) = def.n else {
            return;
        };
        if let Some(label) = &def.label {
            self.labels.insert(n, label.clone());
        }
        if let Some(semitones) = def.trans_semi {
            let transposition = match def.trans_diat {
                Some(diatonic) => Transposition {
                    diatonic,
                    chromatic: semitones,
                },
                None => Transposition::from_chromatic(semitones),
            };
            let first = *self.transpositions.entry(n).or_insert(transposition);
            if first != transposition {
                self.losses.note("transposition changes");
            }
        }
        let mut staff = StaffState::default();
        if let (Some(shape), Some(line)) = (&def.clef_shape, def.clef_line) {
            staff.clef = Some(read_clef(
                shape,
                line,
                def.clef_dis,
                def.clef_dis_place.as_ref(),
                &mut self.losses,
            ));
        }
        if let Some(sig) = def.key_sig {
            staff.key = Some(key_signature(sig, def.key_mode.as_ref(), &mut self.losses));
        }
        if let (Some(beats), Some(beat_type)) = (def.meter_count, def.meter_unit) {
            staff.time = Some(TimeSignature::new(beats, beat_type));
        }
        // For a staff already under way, a later `<staffDef>` changes its
        // clef, key or meter from the next measure on.
        if let Some(current) = self.staff_state.get_mut(&n) {
            current.clef = staff.clef.or(current.clef);
            current.key = staff.key.or(current.key);
            current.time = staff.time.or(current.time);
        }
        self.staff_defs.insert(n, staff);
    }

    fn section(&mut self, content: &[SectionElement]) {
        for element in content {
            match element {
                SectionElement::Measure(measure) => self.measure(measure),
                SectionElement::Ending(ending) => {
                    let numbers = ending
                        .n
                        .as_deref()
                        .map(|n| n.split(',').filter_map(|p| p.trim().parse().ok()).collect())
                        .unwrap_or_default();
                    // Older versions of this plugin marked a one-measure open
                    // ending with a non-standard `@type="discontinue"`.
                    let open_end = ending.lendsym.as_deref() == Some("none")
                        || ending.r#type.as_deref() == Some("discontinue");
                    self.current_ending = Some(OpenEnding {
                        numbers,
                        open_end,
                        start_lens: self.parts.iter().map(|p| p.measures.len()).collect(),
                    });
                    self.section(&ending.content);
                    self.close_ending();
                }
                SectionElement::ScoreDef(score_def) => self.score_def(score_def),
                SectionElement::Section(section) => self.section(&section.content),
            }
        }
    }

    fn measure(&mut self, measure: &mei_scores::cmn::Measure) {
        self.current_measure_number = measure.n.unwrap_or(self.current_measure_number + 1);
        self.current_barline = Barline::default();
        if std::mem::take(&mut self.repeat_start_next) {
            self.current_barline.repeat_start = true;
        }
        match &measure.left {
            Some(BarRendition::RptStart) => self.current_barline.repeat_start = true,
            Some(BarRendition::RptBoth) => {
                // Also closes the repeat ending at the previous measure.
                self.current_barline.repeat_start = true;
                for part in &mut self.parts {
                    if let Some(prev) = part.measures.last_mut() {
                        prev.barline.repeat_end.get_or_insert(2);
                    }
                }
            }
            Some(rend) => {
                // The barline before this measure ends the one before.
                let kind = rend_to_barline_type(rend);
                if kind != BarlineType::Regular {
                    let mut placed = false;
                    for prev in self.parts.iter_mut().filter_map(|p| p.measures.last_mut()) {
                        if prev.barline.kind == BarlineType::Regular {
                            prev.barline.kind = kind;
                        }
                        placed = true;
                    }
                    if !placed {
                        self.losses.note("barline styles");
                    }
                }
            }
            None => {}
        }
        match &measure.right {
            Some(right @ (BarRendition::RptEnd | BarRendition::RptBoth)) => {
                self.current_barline.repeat_end = Some(measure.repeat_count.unwrap_or(2));
                self.repeat_start_next = *right == BarRendition::RptBoth;
            }
            Some(rend) => self.current_barline.kind = rend_to_barline_type(rend),
            None => {}
        }
        self.current_navigation.clear();
        self.staves_this_measure.clear();
        self.measure_ids.clear();
        self.measure_onsets.clear();
        self.deferred_controls.clear();

        self.measure_seq += 1;

        for element in &measure.content {
            match element {
                MeasureElement::Staff(staff) => self.staff(staff),
                MeasureElement::Control(control) => self.control(control),
            }
        }

        // Hairpins from earlier measures ending in this one.
        let seq = self.measure_seq;
        let (now, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.later_hairpin_ends)
            .into_iter()
            .partition(|(at, _, _)| *at == seq);
        self.later_hairpin_ends = later;
        let mut deferred: Vec<_> = now
            .into_iter()
            .map(|(_, staff, tstamp)| {
                (
                    ControlTarget::Tstamp { staff, tstamp },
                    Control::Wedge(Wedge::Stop),
                )
            })
            .collect();
        deferred.append(&mut self.deferred_controls);
        self.deferred_controls = deferred;
        self.resolve_deferred_controls();
        for &n in &self.staves_this_measure {
            if let Some(part) = self.parts.get_mut((n - 1) as usize)
                && let Some(measure) = part.measures.last_mut()
            {
                measure.navigation.clone_from(&self.current_navigation);
            }
        }
    }

    fn staff(&mut self, staff: &mei_scores::shared::Staff) {
        if let Some(n) = staff.n {
            self.current_staff_n = Some(n);
            self.current_voices = Vec::new();
            self.staff_state
                .entry(n)
                .or_insert_with(|| self.staff_defs.get(&n).copied().unwrap_or_default());
            self.ensure_part(n);
        }
        for element in &staff.content {
            match element {
                StaffElement::Layer(layer) => {
                    self.current_layer_n = Some(layer.n.unwrap_or(1));
                    self.current_events = Vec::new();
                    self.layer_cursor = 0.0;
                    let changes_before = self.current_clef_changes.len();
                    self.layer(&layer.content);
                    // A clef after the layer's last event is the next
                    // measure's.
                    while self.current_clef_changes.len() > changes_before
                        && self
                            .current_clef_changes
                            .last()
                            .is_some_and(|c| c.position >= self.layer_cursor - 1e-9)
                    {
                        self.trailing_clef = self.current_clef_changes.pop().map(|c| c.clef);
                    }
                    let number = self.current_layer_n.take().unwrap_or(1);
                    self.current_voices.push(Voice {
                        staff: 0,
                        number,
                        events: std::mem::take(&mut self.current_events),
                    });
                }
                StaffElement::Clef(clef) => self.clef(clef, false),
                StaffElement::KeySig(key) => self.key_sig(key),
                StaffElement::MeterSig(meter) => self.meter_sig(meter),
                StaffElement::Control(control) => self.control(control),
            }
        }
        self.close_staff();
    }

    fn close_staff(&mut self) {
        let Some(n) = self.current_staff_n.take() else {
            return;
        };
        // Signatures set at the measure's start, against what the model
        // already has: a staff's first measure sets them all.
        let start = self.staff_state.get(&n).copied().unwrap_or_default();
        let attributes = match self.model_state.get(&n) {
            None => MeasureAttributes {
                time_signature: start.time,
                key_signature: start.key,
                clef: start.clef,
                ..MeasureAttributes::default()
            },
            Some(prev) => MeasureAttributes {
                time_signature: start.time.filter(|t| prev.time != Some(*t)),
                key_signature: start.key.filter(|k| prev.key != Some(*k)),
                clef: start.clef.filter(|c| prev.clef != Some(*c)),
                ..MeasureAttributes::default()
            },
        };
        let mut clef_changes = std::mem::take(&mut self.current_clef_changes);
        clef_changes.sort_by(|a, b| a.position.total_cmp(&b.position));
        // Several layers may each repeat a change.
        clef_changes.dedup_by(|a, b| (a.position - b.position).abs() < 1e-9 && a.clef == b.clef);
        let mut end = start;
        if let Some(last) = clef_changes.last() {
            end.clef = Some(last.clef);
        }
        self.model_state.insert(n, end);
        if let Some(clef) = self.trailing_clef.take() {
            end.clef = Some(clef);
        }
        self.staff_state.insert(n, end);

        let voices = std::mem::take(&mut self.current_voices);
        let mut directions = std::mem::take(&mut self.current_directions);
        directions.sort_by(|a, b| a.position.total_cmp(&b.position));
        self.parts[(n - 1) as usize].measures.push(Measure {
            directions,
            rehearsal_mark: None,
            clef_changes,
            number: self.current_measure_number,
            attributes,
            voices,
            barline: self.current_barline.clone(),
            navigation: Vec::new(),
        });
        self.staves_this_measure.push(n);
    }

    fn layer(&mut self, content: &[LayerElement]) {
        for element in content {
            match element {
                LayerElement::Note(note) => self.note(note),
                LayerElement::Rest(rest) => {
                    if let Some(lost) = dur_loss(rest.dur.as_ref()) {
                        self.losses.note(lost);
                    }
                    let dur = dur_fraction(rest.dur.as_ref());
                    self.pending_rest = Some((
                        rest.xml_id.clone(),
                        Duration {
                            base: dur_to_note_value(dur),
                            dots: rest.dots.unwrap_or(0),
                            tuplet: None,
                        },
                        rest.fermata.is_some(),
                    ));
                    for control in &rest.content {
                        self.control(control);
                    }
                    if let Some((id, duration, fermata)) = self.pending_rest.take() {
                        let event = Event::Rest(Rest {
                            cue: false,
                            duration,
                            fermata,
                            chord_symbol: self.pending_chord_symbol.take(),
                            dynamic: None,
                            wedge: None,
                            articulations: Vec::new(),
                        });
                        self.push_event(event, id);
                    }
                }
                LayerElement::Chord(chord) => self.chord(chord),
                LayerElement::Beam(beam) => {
                    let start = self.current_events.len();
                    self.beam_depth += 1;
                    self.layer(&beam.content);
                    self.beam_depth -= 1;
                    // Only the outermost `<beam>` makes a group.
                    if self.beam_depth == 0 {
                        mark_beam(&mut self.current_events[start..]);
                    }
                }
                LayerElement::Tuplet(tuplet) => {
                    self.tuplet_stack.push(Tuplet {
                        actual: tuplet.num.unwrap_or(3),
                        normal: tuplet.numbase.unwrap_or(2),
                    });
                    self.layer(&tuplet.content);
                    self.tuplet_stack.pop();
                }
                LayerElement::Clef(clef) => self.clef(clef, true),
                LayerElement::KeySig(key) => self.key_sig(key),
                LayerElement::MeterSig(meter) => self.meter_sig(meter),
                LayerElement::Control(control) => self.control(control),
            }
        }
    }

    /// A `<clef>`: at the start of the measure (before any timed event
    /// of its layer) it sets the staff's clef, later it's a change partway
    /// through.
    fn clef(&mut self, clef: &mei_scores::shared::Clef, in_layer: bool) {
        let (Some(n), Some(shape)) = (self.current_staff_n, &clef.shape) else {
            return;
        };
        let clef = read_clef(
            shape,
            clef.line.unwrap_or(0),
            clef.dis,
            clef.dis_place.as_ref(),
            &mut self.losses,
        );
        if in_layer && self.layer_cursor > 0.0 {
            self.current_clef_changes.push(ClefChange {
                position: self.layer_cursor,
                clef,
                staff: 0,
            });
        } else {
            self.staff_state.entry(n).or_default().clef = Some(clef);
        }
    }

    fn key_sig(&mut self, key: &KeySigElement) {
        if let (Some(n), Some(sig)) = (self.current_staff_n, key.sig) {
            self.staff_state.entry(n).or_default().key =
                Some(key_signature(sig, key.mode.as_ref(), &mut self.losses));
        }
    }

    fn meter_sig(&mut self, meter: &MeterSig) {
        if let (Some(n), Some(beats), Some(beat_type)) =
            (self.current_staff_n, meter.count, meter.unit)
        {
            self.staff_state.entry(n).or_default().time =
                Some(TimeSignature::new(beats, beat_type));
        }
    }

    fn chord(&mut self, chord: &mei_scores::shared::Chord) {
        if let Some(lost) = dur_loss(chord.dur.as_ref()) {
            self.losses.note(lost);
        }
        let (articulations, technical) = artic_marks(&chord.artic);
        self.chord_accum = Some(ChordAccum {
            id: chord.xml_id.clone(),
            dur: dur_fraction(chord.dur.as_ref()),
            dots: chord.dots.unwrap_or(0),
            grace: chord.grace.is_some(),
            grace_slash: chord.grace == Some(Grace::Acc),
            fermata: chord.fermata.is_some(),
            articulations,
            technical,
            ornaments: Vec::new(),
            notes: Vec::new(),
        });
        for element in &chord.content {
            match element {
                ChordElement::Note(note) => self.note(note),
                ChordElement::Artic(artic) => self.artic(&artic.artic),
                ChordElement::Control(control) => self.control(control),
            }
        }
        if let Some(mut chord) = self.chord_accum.take() {
            if let Some(first) = chord.notes.first_mut() {
                first.fermata |= chord.fermata;
                first.articulations.append(&mut chord.articulations);
                first.technical.append(&mut chord.technical);
                first.ornaments.append(&mut chord.ornaments);
                first.dynamic = self.pending_dynamic.take();
                first.wedge = self.pending_wedge.take();
                first.chord_symbol = self.pending_chord_symbol.take();
            }
            self.push_event(Event::Chord(chord.notes), chord.id);
        }
    }

    fn artic(&mut self, codes: &[String]) {
        let (articulations, technical) = artic_marks(codes);
        if let Some(note) = &mut self.pending_note {
            note.articulations.extend(articulations);
            note.technical.extend(technical);
        } else if let Some(chord) = &mut self.chord_accum {
            chord.articulations.extend(articulations);
            chord.technical.extend(technical);
        }
    }

    fn note(&mut self, note: &mei_scores::shared::Note) {
        let (dur, dots, chord_grace, chord_slash) = match &self.chord_accum {
            Some(chord) => (chord.dur, chord.dots, chord.grace, chord.grace_slash),
            None => (
                dur_fraction(note.dur.as_ref()),
                note.dots.unwrap_or(0),
                false,
                false,
            ),
        };
        if self.chord_accum.is_none()
            && let Some(lost) = dur_loss(note.dur.as_ref())
        {
            self.losses.note(lost);
        }
        if note.accid_ges.as_ref().is_some_and(accid_ges_is_lost) {
            self.losses
                .note("accidentals beyond double sharps and flats, read as natural");
        }
        let alter = note.accid_ges.as_ref().map(accid_ges_to_alter).unwrap_or(0);
        let tie = note
            .tie
            .as_ref()
            .map(attr_to_tie)
            .unwrap_or(scores_core::Tie::None);

        let (articulations, technical) = artic_marks(&note.artic);
        self.pending_note = Some(PendingNote {
            id: note.xml_id.clone(),
            pitch: Pitch::new(pname_to_step(note.pname), alter, note.oct.unwrap_or(4)),
            duration: Duration {
                base: dur_to_note_value(dur),
                dots,
                tuplet: None,
            },
            tie,
            grace: chord_grace || note.grace.is_some(),
            // `acc`, an acciaccatura, is the slashed grace note.
            grace_slash: chord_slash || note.grace == Some(Grace::Acc),
            fermata: note.fermata.is_some(),
            articulations,
            technical,
            ornaments: Vec::new(),
        });
        for element in &note.content {
            match element {
                NoteElement::Artic(artic) => self.artic(&artic.artic),
                NoteElement::Control(control) => self.control(control),
            }
        }

        let Some(pending) = self.pending_note.take() else {
            return;
        };
        let mut note = Note::new(pending.pitch, pending.duration, pending.tie);
        note.grace = pending.grace;
        note.grace_slash = pending.grace && pending.grace_slash;
        note.fermata = pending.fermata;
        note.articulations = pending.articulations;
        note.technical = pending.technical;
        note.ornaments = pending.ornaments;

        match &mut self.chord_accum {
            Some(chord) => {
                if let (Some(id), Some(staff)) = (pending.id, self.current_staff_n) {
                    let loc = EventLoc {
                        staff,
                        voice_index: self.current_voices.len(),
                        event_index: self.current_events.len(),
                        note_index: Some(chord.notes.len()),
                        position: self.layer_cursor,
                    };
                    self.measure_ids.insert(id, loc);
                }
                chord.notes.push(note);
            }
            None => {
                note.dynamic = self.pending_dynamic.take();
                note.wedge = self.pending_wedge.take();
                note.chord_symbol = self.pending_chord_symbol.take();
                self.push_event(Event::Note(note), pending.id);
            }
        }
    }

    /// Attaches a fermata/ornament found outside any `@startid`: nested in a
    /// `<note>`/`<rest>`/`<chord>` as this plugin writes them.
    fn attach_nested(&mut self, control: Control, position: &att::ControlEvent) {
        if let Some(note) = &mut self.pending_note {
            match control {
                Control::Fermata => note.fermata = true,
                Control::Ornament(o) => note.ornaments.push(o),
                _ => {}
            }
        } else if let Some(chord) = &mut self.chord_accum {
            match control {
                Control::Fermata => chord.fermata = true,
                Control::Ornament(o) => chord.ornaments.push(o),
                _ => {}
            }
        } else if let Some((_, _, fermata)) = &mut self.pending_rest {
            if matches!(control, Control::Fermata) {
                *fermata = true;
            } else {
                self.losses.note(control_loss(&control));
            }
        } else if let Some(target) = control_target(position) {
            self.deferred_controls.push((target, control));
        } else {
            self.losses.note(control_loss(&control));
        }
    }

    fn control(&mut self, control: &ControlElement) {
        match control {
            ControlElement::Harm(harm) => {
                self.text_control(TextControl::Harm, &harm.control, None, &harm.text)
            }
            ControlElement::Dynam(dynam) => {
                self.text_control(TextControl::Dynam, &dynam.control, None, &dynam.text)
            }
            ControlElement::Dir(dir) => {
                self.text_control(TextControl::Dir, &dir.control, None, &dir.text)
            }
            ControlElement::RepeatMark(mark) => self.text_control(
                TextControl::RepeatMark,
                &mark.control,
                mark.func.as_ref(),
                &mark.text,
            ),
            ControlElement::Hairpin(hairpin) => self.hairpin(hairpin),
            ControlElement::Fermata(fermata) => {
                self.attach_nested(Control::Fermata, &fermata.control)
            }
            ControlElement::Trill(trill) => {
                self.attach_nested(Control::Ornament(Ornament::TrillMark), &trill.control)
            }
            ControlElement::Mordent(mordent) => {
                let ornament = if mordent.form == Some(OrnamentForm::Upper) {
                    Ornament::InvertedMordent
                } else {
                    Ornament::Mordent
                };
                self.attach_nested(Control::Ornament(ornament), &mordent.control);
            }
            ControlElement::Turn(turn) => {
                let ornament = if turn.form == Some(OrnamentForm::Lower) {
                    Ornament::InvertedTurn
                } else {
                    Ornament::Turn
                };
                self.attach_nested(Control::Ornament(ornament), &turn.control);
            }
            ControlElement::Ornam(ornam) => {
                let kind = ornam.r#type.as_deref().unwrap_or_default();
                let ornament = generic_kind_to_ornament(kind, ornam.count);
                self.attach_nested(Control::Ornament(ornament), &ornam.control);
            }
            ControlElement::Navigation(kind) => {
                if let Some(navigation) = type_to_navigation(kind) {
                    self.current_navigation.push(navigation);
                }
            }
        }
    }

    fn hairpin(&mut self, hairpin: &Hairpin) {
        let wedge = hairpin.form.as_ref().and_then(form_to_wedge);
        match control_target(&hairpin.control) {
            Some(target) => {
                // The end is on the hairpin's staff: its `@staff`, or else
                // that of the event it starts at.
                let end_at = |tstamp| match (&target, hairpin.control.staff.first()) {
                    (ControlTarget::Tstamp { staff, .. }, _) | (_, Some(staff)) => {
                        ControlTarget::Tstamp {
                            staff: *staff,
                            tstamp,
                        }
                    }
                    (ControlTarget::Id(id) | ControlTarget::TstampBeside { id, .. }, None) => {
                        ControlTarget::TstampBeside {
                            id: id.clone(),
                            tstamp,
                        }
                    }
                };
                // `@endid` only finds events in the same measure; `@tstamp2`
                // may end it measures later.
                let tstamp2 = hairpin.tstamp2.as_deref().and_then(|t| {
                    let (measures, beat) = t.split_once("m+")?;
                    Some((
                        measures.trim().parse::<u32>().ok()?,
                        beat.trim().parse().ok()?,
                    ))
                });
                let end = if let Some(id) = hairpin.end_id() {
                    Some(ControlTarget::Id(id.to_string()))
                } else {
                    match tstamp2 {
                        Some((0, beat)) => Some(end_at(beat)),
                        Some((measures, tstamp)) => {
                            if wedge.is_some() {
                                self.deferred_controls.push((
                                    target.clone(),
                                    Control::HairpinEnd {
                                        measures,
                                        tstamp,
                                        staff: hairpin.control.staff.first().copied(),
                                    },
                                ));
                            }
                            None
                        }
                        None => {
                            if hairpin.tstamp2.is_some() {
                                self.losses.note("hairpin ends past the barline");
                            }
                            None
                        }
                    }
                };
                match wedge {
                    Some(wedge) => self.deferred_controls.push((target, Control::Wedge(wedge))),
                    None => self.losses.note("hairpins"),
                }
                if let Some(end) = end {
                    self.deferred_controls
                        .push((end, Control::Wedge(Wedge::Stop)));
                }
            }
            None => match wedge {
                Some(wedge) => {
                    if self.pending_wedge.is_some() {
                        self.losses.note("hairpins");
                    }
                    self.pending_wedge = Some(wedge);
                }
                None => self.losses.note("hairpins"),
            },
        }
    }

    fn text_control(
        &mut self,
        kind: TextControl,
        position: &att::ControlEvent,
        func: Option<&RepeatMarkFunc>,
        text: &str,
    ) {
        let control = match kind {
            TextControl::Dynam if !text.trim().is_empty() => {
                Control::Dynamic(text_to_dynamic(text.trim()))
            }
            TextControl::Harm => match ChordSymbol::parse(text) {
                Some(symbol) => Control::ChordSymbol(symbol),
                None => {
                    if !text.trim().is_empty() {
                        self.losses.note("chord symbols");
                    }
                    return;
                }
            },
            TextControl::RepeatMark | TextControl::Dir => {
                let func = if kind == TextControl::RepeatMark {
                    func
                } else {
                    None
                };
                match repeat_mark_to_navigation(func, text) {
                    Some(navigation) => self.current_navigation.push(navigation),
                    None if kind == TextControl::RepeatMark => self.losses.note("repeat marks"),
                    None if !text.trim().is_empty() => self.direction(position, text.trim()),
                    None => {}
                }
                return;
            }
            _ => return,
        };
        match control_target(position) {
            Some(target) => self.deferred_controls.push((target, control)),
            None => match control {
                Control::Dynamic(d) => {
                    if self.pending_dynamic.is_some() {
                        self.losses.note("dynamics");
                    }
                    self.pending_dynamic = Some(d);
                }
                Control::ChordSymbol(c) => {
                    if self.pending_chord_symbol.is_some() {
                        self.losses.note("chord symbols");
                    }
                    self.pending_chord_symbol = Some(c);
                }
                _ => {}
            },
        }
    }

    /// A `<dir>`'s text: at its `@tstamp`, at the event it points at, or
    /// (written in a layer, without either) where the layer has got to.
    fn direction(&mut self, position: &att::ControlEvent, text: &str) {
        if let Some(target) = control_target(position) {
            self.deferred_controls
                .push((target, Control::Direction(text.to_string())));
        } else if self.current_staff_n.is_some() {
            self.current_directions.push(Direction {
                position: self.layer_cursor,
                text: text.to_string(),
                placement: Placement::Above,
                staff: 0,
            });
        } else {
            self.losses.note("text directions");
        }
    }

    /// Quarter notes from the measure's start to beat `tstamp` of `staff`.
    fn tstamp_position(&self, staff: u32, tstamp: f64) -> f64 {
        let unit = self.staff_state.get(&staff).and_then(|s| s.time);
        let unit = unit.map_or(4, |t| t.beat_type.max(1)) as f64;
        ((tstamp - 1.0) * 4.0 / unit).max(0.0)
    }

    fn close_ending(&mut self) {
        let Some(ending) = self.current_ending.take() else {
            return;
        };
        for (index, part) in self.parts.iter_mut().enumerate() {
            let start = ending.start_lens.get(index).copied().unwrap_or(0);
            let count = part.measures.len().saturating_sub(start);
            if count == 0 {
                continue;
            }
            part.measures[start].barline.ending = Some(Ending {
                numbers: ending.numbers.clone(),
                measures: count as u32,
                closed: !ending.open_end,
            });
        }
    }

    fn push_event(&mut self, mut event: Event, id: Option<String>) {
        if let Some(&tuplet) = self.tuplet_stack.last() {
            match &mut event {
                Event::Note(n) => n.duration.tuplet = Some(tuplet),
                Event::Rest(r) => r.duration.tuplet = Some(tuplet),
                Event::Chord(notes) => {
                    for n in notes.iter_mut() {
                        n.duration.tuplet = Some(tuplet);
                    }
                }
            }
        }
        if let Some(staff) = self.current_staff_n {
            let loc = EventLoc {
                staff,
                voice_index: self.current_voices.len(),
                event_index: self.current_events.len(),
                note_index: None,
                position: self.layer_cursor,
            };
            if let Some(id) = id {
                self.measure_ids.insert(id, loc);
            }
            let grace = match &event {
                Event::Note(n) => n.grace,
                Event::Chord(notes) => notes.first().is_some_and(|n| n.grace),
                Event::Rest(_) => false,
            };
            if !grace {
                // MEI's @tstamp counts beats of the meter's unit, from 1.
                let unit = self.staff_state.get(&staff).and_then(|s| s.time);
                let unit = unit.map_or(4, |t| t.beat_type) as f64;
                let tstamp = 1.0 + self.layer_cursor * unit / 4.0;
                self.measure_onsets.push((loc, tstamp));
                self.layer_cursor += event.duration().quarter_length();
            }
        }
        self.current_events.push(event);
    }

    /// For `@tstamp`: the event starting exactly there (lowest layer first),
    /// else the latest one starting before it.
    fn find_onset(&self, staff: u32, tstamp: f64) -> Option<EventLoc> {
        let on_staff = || self.measure_onsets.iter().filter(|(l, _)| l.staff == staff);
        on_staff()
            .filter(|(_, t)| (t - tstamp).abs() < 1e-3)
            .min_by_key(|(l, _)| l.voice_index)
            .or_else(|| {
                on_staff().filter(|(_, t)| *t <= tstamp).max_by(|a, b| {
                    a.1.total_cmp(&b.1)
                        .then(b.0.voice_index.cmp(&a.0.voice_index))
                })
            })
            .or_else(|| on_staff().next())
            .map(|(l, _)| *l)
    }

    fn resolve_deferred_controls(&mut self) {
        for (target, control) in std::mem::take(&mut self.deferred_controls) {
            // A direction sits at its own beat, not an event's.
            if let Control::Direction(text) = &control {
                let at = match &target {
                    ControlTarget::Tstamp { staff, tstamp } => {
                        Some((*staff, self.tstamp_position(*staff, *tstamp)))
                    }
                    ControlTarget::Id(id) => {
                        self.measure_ids.get(id).map(|l| (l.staff, l.position))
                    }
                    ControlTarget::TstampBeside { id, tstamp } => self
                        .measure_ids
                        .get(id)
                        .map(|l| (l.staff, self.tstamp_position(l.staff, *tstamp))),
                };
                let measure = at
                    .filter(|(staff, _)| self.staves_this_measure.contains(staff))
                    .and_then(|(staff, position)| {
                        let measure = self
                            .parts
                            .get_mut((staff - 1) as usize)?
                            .measures
                            .last_mut()?;
                        Some((measure, position))
                    });
                match measure {
                    Some((measure, position)) => {
                        measure.directions.push(Direction {
                            position,
                            text: text.clone(),
                            placement: Placement::Above,
                            staff: 0,
                        });
                        measure
                            .directions
                            .sort_by(|a, b| a.position.total_cmp(&b.position));
                    }
                    None => self.losses.note("text directions"),
                }
                continue;
            }
            let loc = match target {
                ControlTarget::Id(id) => self.measure_ids.get(&id).copied(),
                ControlTarget::Tstamp { staff, tstamp } => self.find_onset(staff, tstamp),
                ControlTarget::TstampBeside { id, tstamp } => self
                    .measure_ids
                    .get(&id)
                    .and_then(|start| self.find_onset(start.staff, tstamp)),
            };
            let Some(loc) = loc.filter(|loc| self.staves_this_measure.contains(&loc.staff)) else {
                self.losses.note(control_loss(&control));
                continue;
            };
            if let Control::HairpinEnd {
                measures,
                tstamp,
                staff,
            } = control
            {
                self.later_hairpin_ends.push((
                    self.measure_seq + measures,
                    staff.unwrap_or(loc.staff),
                    tstamp,
                ));
                continue;
            }
            let event = self
                .parts
                .get_mut((loc.staff - 1) as usize)
                .and_then(|p| p.measures.last_mut())
                .and_then(|m| m.voices.get_mut(loc.voice_index))
                .and_then(|v| v.events.get_mut(loc.event_index));
            match event {
                Some(event) => apply_control(event, loc.note_index, control, &mut self.losses),
                None => self.losses.note(control_loss(&control)),
            }
        }
    }
}

/// Dynamics, wedges and chord symbols on a chord always go on its first
/// note (the model's convention); fermatas/ornaments pointing at one
/// specific note of a chord stay on that note.
fn apply_control(
    event: &mut Event,
    note_index: Option<usize>,
    control: Control,
    losses: &mut LossReport,
) {
    match event {
        Event::Rest(rest) => match control {
            Control::Fermata => rest.fermata = true,
            Control::ChordSymbol(c) => rest.chord_symbol = Some(c),
            other => losses.note(control_loss(&other)),
        },
        Event::Note(_) | Event::Chord(_) => {
            let note = match event {
                Event::Note(n) => Some(n),
                Event::Chord(notes) => {
                    let index = match control {
                        Control::Fermata | Control::Ornament(_) => note_index.unwrap_or(0),
                        _ => 0,
                    };
                    notes.get_mut(index)
                }
                Event::Rest(_) => None,
            };
            let Some(note) = note else {
                losses.note(control_loss(&control));
                return;
            };
            match control {
                Control::Dynamic(d) => note.dynamic = Some(d),
                Control::Wedge(w) => note.wedge = Some(w),
                Control::ChordSymbol(c) => note.chord_symbol = Some(c),
                Control::Fermata => note.fermata = true,
                Control::Ornament(o) => note.ornaments.push(o),
                // Placed before they get here.
                other @ (Control::Direction(_) | Control::HairpinEnd { .. }) => {
                    losses.note(control_loss(&other))
                }
            }
        }
    }
}
