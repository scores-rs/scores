//! Converts a `guitarpro::model::optimized::LoadedScore` (parsed from an
//! `.mscz` archive) into a [`Score`]. See the module docs in [`crate`] for
//! what the `guitarpro` crate's mscz converter carries.

use crate::convert::{
    articulation_to_model, barline_to_model, chord_symbol_to_model, clef_to_model,
    duration_to_model, dynamic_to_model, fingering_to_model, key_signature_to_model,
    navigation_to_model, notehead_to_model, ornament_to_model, pitch_to_model, slur_to_model,
    transposition_to_model, wedge_to_model,
};
use guitarpro::model::optimized::beat::{Beat as OptBeat, GraceNote};
use guitarpro::model::optimized::effect::{BeatEvent, HairpinKind};
use guitarpro::model::optimized::global::InstrumentKind;
use guitarpro::model::optimized::metadata::Mode as OptMode;
use guitarpro::model::optimized::note::{
    Articulation as OptArticulation, FingeringKind, Note as OptNote, NoteValue as OptNoteValue,
    Notehead as OptNotehead, TieType,
};
use guitarpro::model::optimized::timeline::{EndingKind, JumpKind, MeasureDef};
use guitarpro::model::optimized::track::StaffDisplay;
use scores_core::{
    Barline, Clef, Duration, Ending, Event, Instrument, KeySignature, LossReport, Measure,
    MeasureAttributes, Note, NoteValue, Part, Result, Score, ScoresError, Tempo, Tie,
    TimeSignature, Transposition, Voice,
};
use scores_core::{Credits, Pitch, TabPosition};

pub fn read(data: &[u8], losses: &mut LossReport) -> Result<Score> {
    let file = guitarpro::read_mscz_bytes(data)
        .map_err(|e| ScoresError::Parse(format!("invalid MuseScore file: {e}")))?;
    // `guitarpro` reads a part's first staff only: each further staff is
    // read as a part of its own, and joined back to its part afterwards.
    let (mscx, staves_per_part) = one_staff_per_part(&file.mscx);
    let outcome = guitarpro::convert::mscz::mscx_to_loaded_score(&mscx);
    // What `guitarpro`'s converter dropped, by MuseScore's element names.
    for (feature, count) in outcome.report.iter() {
        losses.note_n(feature, count as usize);
    }
    note_unread_elements(&file.mscx, losses);
    let loaded = outcome.score.score;
    // Fingerings the parser didn't attach to a note.
    losses.note_n(
        "fingerings",
        count_elements(&file.mscx.raw_xml, "Fingering").saturating_sub(carried_fingerings(&loaded)),
    );
    let modes = loaded
        .timeline
        .iter()
        .filter_map(|def| def.key_signature)
        .filter(|key| !matches!(key.mode, OptMode::Major | OptMode::Minor))
        .count();
    losses.note_n("church modes, read as major", modes);

    let title = (!loaded.metadata.title.is_empty()).then(|| loaded.metadata.title.clone());
    let composer = loaded.metadata.composer.clone();
    let meta = |name: &str| {
        file.mscx
            .meta(name)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    let credits = Credits {
        subtitle: meta("subtitle"),
        lyricist: meta("lyricist"),
        arranger: meta("arranger"),
        copyright: loaded
            .metadata
            .copyright
            .clone()
            .or_else(|| meta("copyright")),
    };

    let timeline_attrs: Vec<MeasureAttributes> = loaded
        .timeline
        .iter()
        .map(|def| MeasureAttributes {
            lower_clefs: Vec::new(),
            time_signature: def
                .time_signature
                .map(|ts| TimeSignature::new(ts.numerator, ts.denominator)),
            key_signature: def.key_signature.map(key_signature_to_model),
            clef: None,
            tempo: def.tempo.map(|bpm| Tempo { bpm }),
        })
        .collect();

    let repeat_starts: Vec<bool> = loaded
        .timeline
        .iter()
        .map(|def| {
            def.navigation
                .iter()
                .any(|ev| ev.kind == JumpKind::RepeatOpen)
        })
        .collect();
    let repeat_ends: Vec<Option<u32>> = loaded
        .timeline
        .iter()
        .map(|def| {
            def.navigation
                .iter()
                .find(|ev| ev.kind == JumpKind::RepeatClose)
                .map(|ev| ev.repeat_count.unwrap_or(2) as u32)
        })
        .collect();

    // Endings and jumps/markers are system-wide, on the timeline.
    let endings = endings(&loaded.timeline);
    let navigation: Vec<Vec<_>> = loaded
        .timeline
        .iter()
        .map(|def| {
            def.navigation
                .iter()
                .filter_map(|ev| navigation_to_model(ev.kind))
                .collect()
        })
        .collect();

    let rehearsal_marks = rehearsal_marks(&loaded, losses);

    let mut parts = Vec::new();
    for track in &loaded.tracks {
        let opt_instrument = loaded.instruments.get(track.instrument.0 as usize);
        let name = opt_instrument
            .map(|instrument| instrument.name.clone())
            .filter(|name| !name.is_empty());
        // A drum set: its notes are drum-map pitches, and its program
        // isn't an instrument's.
        let drums = opt_instrument.is_some_and(|i| matches!(i.kind, InstrumentKind::Percussion));
        let instrument = Instrument {
            midi_program: opt_instrument.map(|i| i.midi_program).filter(|_| !drums),
            transposition: transposition_to_model(
                opt_instrument.and_then(|i| i.transpose.as_ref()),
            ),
        };
        let transposition = instrument.transposition;
        let staff = track
            .staves
            .first()
            .and_then(|staff_id| loaded.staves.get(staff_id.0 as usize));
        if staff.is_some_and(|staff| staff.display == StaffDisplay::NotationTab) {
            losses.note("tablature staves linked to notation, read as notation");
        }
        // A stringed instrument's strings, lowest first in MuseScore.
        let tuning: Vec<Pitch> = match opt_instrument.map(|i| &i.kind) {
            Some(InstrumentKind::Stringed { tuning, .. }) => {
                tuning.iter().rev().map(|&p| pitch_to_model(p)).collect()
            }
            _ => Vec::new(),
        };
        let clef = staff
            .map(|staff| clef_to_model(staff.clef))
            .map(|clef| if drums { Clef::Percussion } else { clef });

        let mut measures = Vec::with_capacity(loaded.timeline.len());
        let mut sounding_key = KeySignature::default();
        for (index, def) in loaded.timeline.iter().enumerate() {
            let mut attributes = timeline_attrs[index].clone();
            // MuseScore's key is the sounding one; the model's the written,
            // with notes spelled to match it.
            if let Some(key) = &mut attributes.key_signature {
                sounding_key = *key;
                *key = transposition.written_key(*key);
            }
            let interval = transposition.for_sounding_key(sounding_key);
            attributes.clef = if index == 0 {
                Some(clef.unwrap_or(Clef::Treble))
            } else {
                track
                    .measures
                    .get(&def.index)
                    .and_then(|data| data.clef)
                    .map(clef_to_model)
            };

            let measure_data = track.measures.get(&def.index);
            // A track's own barline replaces the timeline's.
            let barline = Barline {
                kind: measure_data
                    .and_then(|data| data.barline_right.as_ref())
                    .or(def.barline_right.as_ref())
                    .map(|b| barline_to_model(b.style))
                    .unwrap_or_default(),
                repeat_start: repeat_starts[index],
                repeat_end: repeat_ends[index],
                ending: endings[index].clone(),
            };

            let mut voices: Vec<Voice> = Vec::new();
            if let Some(measure_data) = measure_data {
                let mut voice_ids: Vec<&u8> = measure_data.voices.keys().collect();
                voice_ids.sort();
                for &voice_id in voice_ids {
                    let voice = &measure_data.voices[&voice_id];
                    let events = voice
                        .beats
                        .iter()
                        .flat_map(|beat| beat_events(beat, interval, losses))
                        .collect();
                    voices.push(Voice {
                        staff: 0,
                        number: voice_id + 1,
                        events,
                    });
                }
            }
            if voices.is_empty() {
                voices.push(Voice {
                    staff: 0,
                    number: 1,
                    events: Vec::new(),
                });
            }

            measures.push(Measure {
                directions: Vec::new(),
                rehearsal_mark: rehearsal_marks[index].clone(),
                clef_changes: Vec::new(),
                number: (index + 1) as u32,
                attributes,
                voices,
                barline,
                navigation: navigation[index].clone(),
            });
        }

        pair_glissando_stops(&mut measures);
        parts.push(Part {
            capo: 0,
            tuning,
            staves: 1,
            short_name: opt_instrument
                .and_then(|i| i.abbreviation.clone())
                .filter(|name| !name.trim().is_empty()),
            id: format!("P{}", parts.len() + 1),
            name,
            measures,
            instrument,
        });
    }

    if parts.is_empty() {
        return Err(ScoresError::Parse(
            "MuseScore file contains no tracks".into(),
        ));
    }
    // Each part's staves joined back into one part.
    let mut staves = parts.into_iter();
    let parts: Vec<Part> = staves_per_part
        .iter()
        .map(|&count| Part::from_staves(staves.by_ref().take(count).collect()))
        .enumerate()
        .map(|(index, part)| Part {
            id: format!("P{}", index + 1),
            ..part
        })
        .collect();

    Ok(Score {
        pieces: Vec::new(),
        credits,
        title,
        composer,
        parts,
    })
}

/// `mscx` with each part's further staves split off into parts of their
/// own (each right after its part, with the instrument's clef for it), and
/// how many staves each part had.
fn one_staff_per_part(mscx: &guitarpro::Mscx) -> (guitarpro::Mscx, Vec<usize>) {
    let mut split = mscx.clone();
    let mut counts = Vec::with_capacity(mscx.parts.len());
    split.parts = Vec::with_capacity(mscx.parts.len());
    for part in &mscx.parts {
        // A tablature staff beside a notation staff is a linked copy of it
        // (MuseScore keeps the string and fret on the notation staff's notes
        // too): only the notation staves are read.
        let is_tab = |staff: &guitarpro::model::mscz::mscx::Staff| {
            staff
                .type_name
                .as_deref()
                .is_some_and(|t| t.to_ascii_lowercase().contains("tab"))
        };
        let notation = part.staves.iter().any(|s| !is_tab(s));
        let kept: Vec<usize> = (0..part.staves.len())
            .filter(|&i| !(notation && is_tab(&part.staves[i])))
            .collect();
        counts.push(kept.len().max(1));
        if kept.len() <= 1 {
            let mut one = part.clone();
            if let Some(&index) = kept.first()
                && part.staves.len() > 1
            {
                one.staves = vec![part.staves[index].clone()];
            }
            split.parts.push(one);
            continue;
        }
        for (index, staff) in part
            .staves
            .iter()
            .enumerate()
            .filter(|(i, _)| kept.contains(i))
        {
            let mut one = part.clone();
            one.staves = vec![staff.clone()];
            if let Some(instrument) = &mut one.instrument {
                instrument.clefs = instrument
                    .clefs
                    .iter()
                    .filter(|(of, _)| *of == index)
                    .map(|(_, clef)| (0, clef.clone()))
                    .collect();
            }
            split.parts.push(one);
        }
    }
    (split, counts)
}

/// The credits (`<metaTag>`s) beyond title, subtitle, composer, lyricist,
/// arranger and copyright, which the model has no place for: one per tag
/// with text. A movement title is one too when the work title is the
/// title.
const CREDIT_TAGS: [&str; 6] = [
    "translator",
    "poet",
    "artist",
    "album",
    "workNumber",
    "movementNumber",
];

/// What `guitarpro`'s MSCX parser skips without a word: credits beyond
/// title and composer, and elements it doesn't read at all, counted in
/// the raw XML (MuseScore escapes `<` in text, so a tag is an element).
fn note_unread_elements(mscx: &guitarpro::Mscx, losses: &mut LossReport) {
    let filled = |name: &str| mscx.meta(name).is_some_and(|v| !v.trim().is_empty());
    let mut credits = CREDIT_TAGS.iter().filter(|name| filled(name)).count();
    if filled("workTitle") && filled("movementTitle") {
        credits += 1;
    }
    losses.note_n(
        "credits beyond title, subtitle, composer, lyricist, arranger and copyright",
        credits,
    );

    const ELEMENTS: [(&str, &str); 10] = [
        ("staffMove", "cross-staff notes"),
        ("Tuplet", "tuplets"),
        ("Lyrics", "lyrics"),
        ("StaffText", "text directions"),
        ("SystemText", "text directions"),
        ("Expression", "text directions"),
        ("InstrumentChange", "instrument changes"),
        ("Ottava", "ottava lines"),
        ("Pedal", "pedal marks"),
        ("Arpeggio", "arpeggios"),
    ];
    for (element, feature) in ELEMENTS {
        losses.note_n(feature, count_elements(&mscx.raw_xml, element));
    }
}

/// How many fingerings `guitarpro` carried on notes, grace notes included.
fn carried_fingerings(loaded: &guitarpro::model::optimized::global::Score) -> usize {
    loaded
        .tracks
        .iter()
        .flat_map(|track| track.measures.values())
        .flat_map(|measure| measure.voices.values())
        .flat_map(|voice| &voice.beats)
        .flat_map(|beat| {
            beat.notes
                .iter()
                .chain(beat.grace_notes.iter().map(|grace| &grace.note))
        })
        .map(|note| note.fingerings.len())
        .sum()
}

/// How many `<name>` elements `xml` has (start or empty tags).
/// Counts tag occurrences by string matching — may over-count inside
/// comments or CDATA, which MuseScore files don't normally contain.
fn count_elements(xml: &str, name: &str) -> usize {
    let tag = format!("<{name}");
    xml.match_indices(&tag)
        .filter(|(at, _)| {
            matches!(
                xml.as_bytes().get(at + tag.len()),
                Some(b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n')
            )
        })
        .count()
}

/// Each measure's rehearsal mark. MuseScore's are system-wide (shown over
/// the top staff, and in each part's own score), so it goes on every
/// part's measure. The model has one per measure, at its start: a later
/// one is moved there, and more than one reported (the first kept; a copy
/// on another staff at the same place is the same mark).
fn rehearsal_marks(
    loaded: &guitarpro::model::optimized::global::Score,
    losses: &mut LossReport,
) -> Vec<Option<String>> {
    loaded
        .timeline
        .iter()
        .map(|def| {
            let mut marks: Vec<(u32, &String)> = Vec::new();
            for track in &loaded.tracks {
                let Some(data) = track.measures.get(&def.index) else {
                    continue;
                };
                let mut voice_ids: Vec<&u8> = data.voices.keys().collect();
                voice_ids.sort();
                for voice_id in voice_ids {
                    for beat in &data.voices[voice_id].beats {
                        marks.extend(beat.events.iter().filter_map(|event| match event {
                            BeatEvent::Rehearsal(mark) => Some((beat.tick_offset, &mark.label)),
                            _ => None,
                        }));
                    }
                }
            }
            // Earliest first, in staff and voice order at one time.
            marks.sort_by_key(|&(tick, _)| tick);
            let mut seen = Vec::new();
            marks.retain(|mark| {
                let new = !seen.contains(mark);
                if new {
                    seen.push(*mark);
                }
                new
            });
            let (&(tick, label), more) = marks.split_first()?;
            if tick != 0 {
                losses.note("rehearsal marks within a measure, moved to its start");
            }
            losses.note_n(
                "several rehearsal marks in a measure (first kept)",
                more.len(),
            );
            Some(label.clone())
        })
        .collect()
}

/// Each measure's ending: a volta starts at a timeline measure's left
/// barline and stops at a later (or the same) one's right barline.
fn endings(timeline: &[MeasureDef]) -> Vec<Option<Ending>> {
    let mut out = vec![None; timeline.len()];
    for (start, def) in timeline.iter().enumerate() {
        let Some(ending) = def
            .barline_left
            .as_ref()
            .and_then(|b| b.ending.as_ref())
            .filter(|e| e.kind == EndingKind::Start)
        else {
            continue;
        };
        let end = timeline[start..]
            .iter()
            .enumerate()
            .find_map(|(offset, def)| {
                let kind = def.barline_right.as_ref()?.ending.as_ref()?.kind;
                (kind != EndingKind::Start).then_some((offset, kind))
            });
        if let Some((offset, kind)) = end {
            out[start] = Some(Ending {
                numbers: ending.numbers.clone(),
                measures: offset as u32 + 1,
                closed: kind == EndingKind::Stop,
            });
        }
    }
    out
}

/// A beat's event, with its grace notes as events of their own around it.
fn beat_events(
    beat: &OptBeat,
    transposition: Transposition,
    losses: &mut LossReport,
) -> Vec<Event> {
    let (after, before): (Vec<&GraceNote>, Vec<&GraceNote>) =
        beat.grace_notes.iter().partition(|g| g.after);
    let mut events = grace_events(&before, transposition, losses);
    events.push(beat_to_event(beat, transposition, losses));
    events.extend(grace_events(&after, transposition, losses));
    events
}

/// A note value the model has none for, read as a 64th.
fn note_value_losses(value: OptNoteValue, losses: &mut LossReport) {
    match value {
        OptNoteValue::HundredTwentyEighth => losses.note("128th notes, read as 64ths"),
        OptNoteValue::Other(_) => losses.note("notes shorter than a 128th, read as 64ths"),
        _ => {}
    }
}

/// Grace notes as grace events: a note sounding with the one before joins
/// its chord.
fn grace_events(
    graces: &[&GraceNote],
    transposition: Transposition,
    losses: &mut LossReport,
) -> Vec<Event> {
    let mut events: Vec<Event> = Vec::new();
    for grace in graces {
        if let Some(duration) = &grace.duration {
            note_value_losses(duration.base, losses);
        }
        let duration = grace
            .duration
            .as_ref()
            .map_or(Duration::new(NoteValue::Eighth), duration_to_model);
        let Some(mut note) = note_to_model(&grace.note, duration, transposition, losses) else {
            continue;
        };
        note.grace = true;
        note.grace_slash = grace.slash;
        match events.last_mut() {
            Some(Event::Note(previous)) if grace.with_previous => {
                let previous = previous.clone();
                *events.last_mut().expect("checked") = Event::Chord(vec![previous, note]);
            }
            Some(Event::Chord(notes)) if grace.with_previous => notes.push(note),
            _ => events.push(Event::Note(note)),
        }
    }
    for event in &mut events {
        if let Event::Chord(notes) = event {
            merge_chord_marks(notes);
        }
    }
    events
}

/// MuseScore's articulations, ornaments and fermatas belong to a chord, the
/// model's to a chord's first note: each mark of `notes` goes there once.
fn merge_chord_marks(notes: &mut [Note]) {
    let Some((first, rest)) = notes.split_first_mut() else {
        return;
    };
    for note in rest {
        first.fermata |= std::mem::take(&mut note.fermata);
        for articulation in std::mem::take(&mut note.articulations) {
            if !first.articulations.contains(&articulation) {
                first.articulations.push(articulation);
            }
        }
        for ornament in std::mem::take(&mut note.ornaments) {
            if !first.ornaments.contains(&ornament) {
                first.ornaments.push(ornament);
            }
        }
    }
}

/// A note with its marks; a "ghost" note (`pitch: None`) is `None`.
fn note_to_model(
    note: &OptNote,
    duration: Duration,
    transposition: Transposition,
    losses: &mut LossReport,
) -> Option<Note> {
    let Some(pitch) = note.pitch else {
        losses.note("notes without a pitch");
        losses.note_n("fingerings", note.fingerings.len());
        return None;
    };
    // Where a stringed instrument plays it.
    let tab = note
        .string
        .zip(note.fret)
        .map(|(string, fret)| TabPosition { string, fret });
    if matches!(
        note.notehead,
        Some(OptNotehead::ArrowUp | OptNotehead::ArrowDown | OptNotehead::None)
    ) {
        losses.note("noteheads");
    }
    let tie = match note.tie {
        Some(TieType::Start) => Tie::Start,
        Some(TieType::End) => Tie::Stop,
        Some(TieType::Continue) => Tie::StartStop,
        None => Tie::None,
    };
    let written = transposition.written(pitch_to_model(pitch));
    let mut out = Note::new(written, duration, tie);
    out.notehead = notehead_to_model(note.notehead);
    out.tab = tab;
    out.fermata = note.articulations.contains(&OptArticulation::Fermata);
    for art in &note.articulations {
        match art {
            OptArticulation::Other(s) if s == "articUpBowAbove" => {
                out.technical.push(scores_core::Technical::UpBow);
            }
            OptArticulation::Other(s) if s == "articDownBowAbove" => {
                out.technical.push(scores_core::Technical::DownBow);
            }
            other => {
                if let Some(a) = articulation_to_model(other) {
                    out.articulations.push(a);
                }
            }
        }
    }
    out.ornaments = note.ornaments.iter().map(ornament_to_model).collect();
    // Fingerings, string numbers and open strings.
    for fingering in &note.fingerings {
        match fingering_to_model(fingering) {
            Some(technical) => out.technical.push(technical),
            None if fingering.kind == FingeringKind::RightHand => {
                losses.note("right-hand fingerings");
            }
            None => losses.note("fingerings other than numbers"),
        }
    }
    for tech in &note.techniques {
        use guitarpro::model::optimized::note::{TechniqueKind, TechniqueParams};
        if tech.kind == TechniqueKind::Glissando {
            let wavy = matches!(tech.params, TechniqueParams::Glissando { chromatic: false });
            out.spanners.push(scores_core::Spanner::start(
                scores_core::SpannerKind::Glissando { wavy },
            ));
        }
    }
    Some(out)
}

/// Tuplets are never populated by the converter, and a "ghost" note is
/// dropped from whatever chord it was part of. The beat's dynamic, hairpin
/// mark and chord symbol go on its first note.
fn beat_to_event(beat: &OptBeat, transposition: Transposition, losses: &mut LossReport) -> Event {
    note_value_losses(beat.duration.base, losses);
    let duration = duration_to_model(&beat.duration);
    let mut notes: Vec<Note> = beat
        .notes
        .iter()
        .filter_map(|note| note_to_model(note, duration, transposition, losses))
        .collect();
    merge_chord_marks(&mut notes);
    // A hairpin starting here wins over one ending here: a note carries
    // one hairpin mark.
    let hairpins = || {
        beat.events.iter().filter_map(|event| match event {
            BeatEvent::Hairpin(hairpin) => Some(hairpin.kind),
            _ => None,
        })
    };
    let wedge = hairpins()
        .find(|&kind| kind != HairpinKind::Stop)
        .or_else(|| hairpins().next())
        .map(wedge_to_model);
    losses.note_n(
        "several hairpins on one note (one kept)",
        hairpins().count().saturating_sub(1),
    );
    if let Some(first) = notes.first_mut() {
        first.slur = slur_to_model(beat.slur);
        first.fermata |= beat.fermata;
        first.dynamic = beat.dynamic.as_ref().map(dynamic_to_model);
        first.wedge = wedge;
    }
    let mut event = match notes.len() {
        0 => Event::Rest(scores_core::Rest {
            fermata: beat.fermata,
            dynamic: beat.dynamic.as_ref().map(dynamic_to_model),
            wedge,
            ..scores_core::Rest::new(duration)
        }),
        1 => Event::Note(notes.into_iter().next().expect("checked len == 1")),
        _ => Event::Chord(notes),
    };
    event.set_chord_symbol(beat.chord.as_ref().map(chord_symbol_to_model));
    event
}

/// For each voice, find glissando `Start` spanners and add a matching
/// `Stop` on the next non-grace, non-rest note in the same voice.
fn pair_glissando_stops(measures: &mut [Measure]) {
    let mut voice_numbers: Vec<u8> = measures
        .iter()
        .flat_map(|m| m.voices.iter().map(|v| v.number))
        .collect();
    voice_numbers.sort_unstable();
    voice_numbers.dedup();
    for voice_num in voice_numbers {
        let mut pending: Vec<scores_core::SpannerKind> = Vec::new();
        for measure in measures.iter_mut() {
            let Some(voice) = measure.voices.iter_mut().find(|v| v.number == voice_num) else {
                continue;
            };
            for event in &mut voice.events {
                let notes = match event {
                    Event::Note(n) => std::slice::from_mut(n),
                    Event::Chord(ns) => ns.as_mut_slice(),
                    Event::Rest(_) => continue,
                };
                if notes.first().is_some_and(|n| n.grace) {
                    continue;
                }
                let note_count = notes.len();
                for (i, kind) in pending.drain(..).enumerate() {
                    let idx = i.min(note_count - 1);
                    notes[idx].spanners.push(scores_core::Spanner::stop(kind));
                }
                for note in notes.iter() {
                    for spanner in &note.spanners {
                        if spanner.edge == scores_core::SpanEdge::Start
                            && let scores_core::SpannerKind::Glissando { .. } = &spanner.kind
                        {
                            pending.push(spanner.kind.clone());
                        }
                    }
                }
            }
        }
    }
}
