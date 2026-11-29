use scores_core::{
    Duration, Event, LossReport, Measure, MeasureAttributes, Note, Part, Pitch, Rest, Result,
    Score, ScoresError, Tempo, Tie,
};

pub fn read(data: &[u8], losses: &mut LossReport) -> Result<Score> {
    let text = std::str::from_utf8(data)
        .map_err(|e| ScoresError::Parse(format!("input is not valid utf-8: {e}")))?;

    let (name, tones) =
        rtttl::parse(text).map_err(|e| ScoresError::Parse(format!("invalid RTTTL: {e}")))?;
    let (bpm, explicit_bpm) = parse_bpm(text);
    // RTTTL's beat is a quarter note, as the model's.
    let tempo = explicit_bpm.then_some(Tempo {
        bpm: f32::from(bpm),
    });
    let bpm = bpm as f64;

    let mut events = Vec::new();
    for tone in tones {
        let (frequency, duration) =
            tone.map_err(|e| ScoresError::Parse(format!("invalid RTTTL tone: {e}")))?;
        let quarter_length = duration.as_secs_f64() * bpm / 60.0;
        let notated = Duration::from_quarter_length_quantized(quarter_length);
        // The only RTTTL length without a plain notated value is a triplet
        // (`&`), and its nearest plain value is always the dotted one.
        if (notated.quarter_length() - quarter_length).abs() > quarter_length * 1e-3 {
            losses.note("triplets, read as dotted notes");
        }

        events.push(match frequency {
            Some(hz) => {
                // RTTTL's octave digit is the scientific one (`o=5` `a` is
                // A5, 880 Hz), but the crate computes A as 55 * 2^octave Hz,
                // an octave higher (its own source marks this "OUT OF
                // SPEC"), so it's taken back down here.
                let midi_number =
                    (69.0 + 12.0 * (f64::from(hz) / 440.0).log2()).round() as i32 - 12;
                Event::Note(Note::new(
                    Pitch::from_midi_number(midi_number, false),
                    notated,
                    Tie::None,
                ))
            }
            None => Event::Rest(Rest::new(notated)),
        });
    }

    let title = name.trim();
    let title = (!title.is_empty()).then(|| title.to_string());

    Ok(Score {
        pieces: Vec::new(),
        credits: Default::default(),
        title,
        composer: None,
        parts: vec![Part {
            capo: 0,
            tuning: Vec::new(),
            staves: 1,
            short_name: None,
            id: "P1".to_string(),
            name: None,
            measures: vec![Measure::single_voice(
                1,
                MeasureAttributes {
                    tempo,
                    ..Default::default()
                },
                events,
            )],
            instrument: Default::default(),
        }],
    })
}

/// `rtttl::parse` resolves BPM into each tone's wall-clock `Duration`
/// without exposing the value itself, so it's re-read directly from the
/// `b=` default parameter (falling back to the crate's own default of 63).
/// Also says whether the file gives one.
fn parse_bpm(text: &str) -> (u16, bool) {
    let Some(defaults) = text.split(':').nth(1) else {
        return (63, false);
    };
    for part in defaults.split(',') {
        if let Some((key, value)) = part.split_once('=')
            && key.trim().eq_ignore_ascii_case("b")
            && let Ok(bpm) = value.trim().parse()
        {
            return (bpm, true);
        }
    }
    (63, false)
}
