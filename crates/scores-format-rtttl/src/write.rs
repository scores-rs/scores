use scores_core::{
    Duration, Event, LossReport, Note, NoteValue, Part, Pitch, Result, Score, Step, Tie, Tuplet,
    Wedge, playback_order,
};
use scores_core::{Feature, report_unwritten};

/// The tempo (`b=`) a ringtone is written at when the score sets none.
const DEFAULT_BPM: u16 = 120;

/// The tempos the `rtttl` crate reads (the spec allows fewer).
const BPM_RANGE: std::ops::RangeInclusive<u16> = 25..=900;

/// The longest name the format allows.
const MAX_NAME_CHARS: usize = 10;

/// RTTTL is monophonic and has no bar lines or multi-part concept, so only
/// the first part's first voice is written, and only the first note of a
/// chord. Grace notes are dropped, since every RTTTL tone takes real time.
/// Repeats, endings and D.C./D.S./Coda/Fine jumps are unrolled into playback
/// order (see [`playback_order`]), since a ringtone is a single performance.
/// A transposing part is played at sounding pitch, and cue notes (never
/// played) as rests. The first measure's tempo is written as `b=`
/// (rounded into 25-900), 120 if it has none.
pub fn write(score: &Score, losses: &mut LossReport) -> Result<Vec<u8>> {
    let score = scores_core::single_staff_parts(score, losses);
    let score: &Score = &score;
    // A ringtone has no notation: only note values it can't play matter.
    // (64ths are reported with the rest of its losses.)
    report_unwritten(
        score,
        |feature| {
            !matches!(
                feature,
                Feature::NoteValue(_)
                    | Feature::Lyric
                    | Feature::Credit(_)
                    | Feature::Direction
                    | Feature::RehearsalMark
                    | Feature::Piece
            )
        },
        losses,
    );
    let score = score.without_cue_notes();
    let score: &Score = &score;
    let part = score.parts.first().map(Part::at_concert_pitch);
    if let Some(part) = &part {
        note_losses(score, part, losses);
    }
    let events: Vec<&Event> = part
        .as_ref()
        .map(|part| {
            playback_order(&part.measures)
                .into_iter()
                .map(|index| &part.measures[index])
                .flat_map(|m| {
                    m.voices
                        .first()
                        .into_iter()
                        .flat_map(|voice| voice.events.iter())
                        .filter(|event| !is_grace(event))
                })
                .collect()
        })
        .unwrap_or_default();

    let name: String = score
        .title
        .as_deref()
        .unwrap_or("untitled")
        .chars()
        .take(MAX_NAME_CHARS)
        .collect();
    let tones: Vec<String> = events.into_iter().map(tone_token).collect();
    let bpm = written_bpm(part.as_deref());

    Ok(format!("{name}:d=4,o=5,b={bpm}:{}", tones.join(",")).into_bytes())
}

/// The first measure's tempo, rounded into [`BPM_RANGE`].
fn written_bpm(part: Option<&Part>) -> u16 {
    first_tempo(part).map_or(DEFAULT_BPM, |bpm| {
        (bpm.round() as u16).clamp(*BPM_RANGE.start(), *BPM_RANGE.end())
    })
}

fn first_tempo(part: Option<&Part>) -> Option<f32> {
    Some(part?.measures.first()?.attributes.tempo?.bpm)
}

/// Notes in `losses` what of `score` doesn't make it into the ringtone,
/// `part` being its first part at sounding pitch. Counted once per
/// occurrence in the score, not per time it's played after unrolling.
fn note_losses(score: &Score, part: &Part, losses: &mut LossReport) {
    if score
        .title
        .as_deref()
        .is_some_and(|title| title.chars().count() > MAX_NAME_CHARS)
    {
        losses.note("titles, shortened to 10 characters");
    }
    losses.note_n(
        "extra parts",
        score.parts.iter().skip(1).filter(|p| has_notes(p)).count(),
    );

    if let Some(bpm) = first_tempo(Some(part))
        && f32::from(written_bpm(Some(part))) != bpm
    {
        losses.note("tempo marks, rounded");
    }
    let mut current = first_tempo(Some(part));
    for measure in part.measures.iter().skip(1) {
        if let Some(tempo) = measure.attributes.tempo
            && current != Some(tempo.bpm)
        {
            losses.note("tempo changes");
            current = Some(tempo.bpm);
        }
    }
    for measure in &part.measures {
        losses.note_n(
            "extra voices",
            measure
                .voices
                .iter()
                .skip(1)
                .filter(|voice| voice.events.iter().any(|e| !matches!(e, Event::Rest(_))))
                .count(),
        );
        let Some(voice) = measure.voices.first() else {
            continue;
        };
        for event in &voice.events {
            let notes = match event {
                Event::Note(note) => std::slice::from_ref(note),
                Event::Chord(notes) => {
                    if notes.len() > 1 && !notes[0].grace {
                        losses.note("chords");
                    }
                    &notes[..notes.len().min(1)]
                }
                Event::Rest(rest) => {
                    if rest.fermata {
                        losses.note("fermatas");
                    }
                    if rest.chord_symbol.is_some() {
                        losses.note("chord symbols");
                    }
                    duration_losses(&rest.duration, losses);
                    continue;
                }
            };
            for note in notes {
                if note.grace {
                    losses.note("grace notes");
                    continue;
                }
                let octave = Pitch::from_midi_number(note.pitch.to_midi_number(), false).octave;
                if !(0..=8).contains(&octave) {
                    losses.note("notes out of range, moved by octaves");
                }
                duration_losses(&note.duration, losses);
                if matches!(note.tie, Tie::Start | Tie::StartStop) {
                    losses.note("ties");
                }
                if note.slur.starts() {
                    losses.note("slurs");
                }
                if note.fermata {
                    losses.note("fermatas");
                }
                losses.note_n("articulations", note.articulations.len());
                losses.note_n("ornaments", note.ornaments.len());
                if note.dynamic.is_some() {
                    losses.note("dynamics");
                }
                if matches!(
                    note.wedge,
                    Some(Wedge::CrescendoStart | Wedge::DiminuendoStart)
                ) {
                    losses.note("hairpins");
                }
                if note.chord_symbol.is_some() {
                    losses.note("chord symbols");
                }
            }
        }
    }
}

fn has_notes(part: &Part) -> bool {
    part.measures
        .iter()
        .flat_map(|m| &m.voices)
        .flat_map(|v| &v.events)
        .any(|e| !matches!(e, Event::Rest(_)))
}

/// What [`duration_digits`] and [`modifier_suffix`] can't write exactly.
fn duration_losses(duration: &Duration, losses: &mut LossReport) {
    match duration.base {
        NoteValue::SixtyFourth => losses.note("64th notes, written as 32nds"),
        NoteValue::OneHundredTwentyEighth | NoteValue::TwoHundredFiftySixth => {
            losses.note("notes shorter than a 64th, written as 32nds")
        }
        NoteValue::Breve | NoteValue::Long | NoteValue::Maxima => {
            losses.note("notes longer than a whole note, written as whole notes")
        }
        _ => {}
    }
    match duration.tuplet {
        None if duration.dots > 2 => losses.note("triple-dotted notes, written undotted"),
        None => {}
        Some(Tuplet {
            actual: 3,
            normal: 2,
        }) => {
            if duration.dots > 0 {
                losses.note("dotted triplets, written undotted");
            }
        }
        Some(_) => losses.note("tuplets other than triplets"),
    }
}

fn is_grace(event: &Event) -> bool {
    match event {
        Event::Note(note) => note.grace,
        Event::Chord(notes) => notes.first().is_some_and(|n| n.grace),
        Event::Rest(_) => false,
    }
}

fn tone_token(event: &Event) -> String {
    match event {
        Event::Note(note) => note_token(note),
        Event::Rest(rest) => format!(
            "{}p{}",
            duration_digits(rest.duration.base),
            modifier_suffix(&rest.duration)
        ),
        // RTTTL can't represent simultaneous notes - keep only the first (typically highest) voice.
        Event::Chord(notes) => notes.first().map(note_token).unwrap_or_default(),
    }
}

fn note_token(note: &Note) -> String {
    // Re-spell via MIDI number rather than trusting the original step/alter,
    // since RTTTL has no flat sign and no double sharps/flats.
    let respelled = Pitch::from_midi_number(note.pitch.to_midi_number(), false);
    format!(
        "{}{}{}{}{}",
        duration_digits(note.duration.base),
        step_letter(respelled.step),
        if respelled.alter > 0 { "#" } else { "" },
        respelled.octave.clamp(0, 8),
        modifier_suffix(&note.duration),
    )
}

/// RTTTL only allows a duration denominator of 1/2/4/8/16/32 - shorter
/// notes are rounded up to a 32nd, longer ones down to a whole note.
fn duration_digits(value: NoteValue) -> u8 {
    match value {
        NoteValue::Maxima | NoteValue::Long | NoteValue::Breve | NoteValue::Whole => 1,
        NoteValue::Half => 2,
        NoteValue::Quarter => 4,
        NoteValue::Eighth => 8,
        NoteValue::Sixteenth => 16,
        NoteValue::ThirtySecond
        | NoteValue::SixtyFourth
        | NoteValue::OneHundredTwentyEighth
        | NoteValue::TwoHundredFiftySixth => 32,
    }
}

fn step_letter(step: Step) -> char {
    match step {
        Step::A => 'a',
        Step::B => 'b',
        Step::C => 'c',
        Step::D => 'd',
        Step::E => 'e',
        Step::F => 'f',
        Step::G => 'g',
    }
}

/// A trailing dot/double-dot, or (for the common 3:2 case only - this
/// crate's one tuplet extension) `&` for a triplet. Any other tuplet ratio
/// is dropped rather than approximated.
fn modifier_suffix(duration: &Duration) -> &'static str {
    if matches!(
        duration.tuplet,
        Some(Tuplet {
            actual: 3,
            normal: 2
        })
    ) {
        "&"
    } else {
        match duration.dots {
            1 => ".",
            2 => "..",
            _ => "",
        }
    }
}
