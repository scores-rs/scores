use crate::convert::{
    DEFAULT_VELOCITY, chord_to_symbol, direction_to_navigation, ending_numbers_from_bitmask,
    gp_duration_to_model, grace_duration_to_model, note_midi_value, quantize_velocity,
    tremolo_marks_from_speed, velocity_to_dynamic,
};
use crate::lyrics;
use guitarpro::model::legacy::lyric::Lyrics;
use guitarpro::{
    BeatStatus, BeatStrokeDirection, DirectionSign, Fingering, GraceEffectTransition, HarmonicType,
    NoteType, Octave, SlapEffect, SlideType, Song as GpSong, TripletFeel,
};
use scores_core::{
    Arpeggio, Articulation, Barline, BarlineType, Clef, Credits, Direction, Duration, Ending,
    Event, KeySignature, LossReport, Measure, MeasureAttributes, Mode, Note, NoteValue, Notehead,
    Ornament, Part, Pitch, Placement, Rest, Result, Score, ScoresError, Slur, Spanner, SpannerKind,
    TabPosition, Technical, Tie, TimeSignature, Voice,
};
use std::collections::HashMap;

pub fn read(data: &[u8], losses: &mut LossReport) -> Result<Score> {
    let mut song = GpSong::default();
    let read_result = match detect_version(data) {
        Some(Version::Gp3) => song.read_gp3(data),
        Some(Version::Gp4) => song.read_gp4(data),
        Some(Version::Gp5) => song.read_gp5(data),
        Some(Version::Gpx) => song.read_gpx(data),
        Some(Version::Gp7) => song.read_gp(data),
        None => {
            return Err(ScoresError::Unsupported(
                "not a Guitar Pro file (GP3/4/5, GP6 .gpx or GP7+ .gp)".into(),
            ));
        }
    };
    read_result.map_err(|e| ScoresError::Parse(format!("invalid Guitar Pro file: {e}")))?;

    let title = trimmed(&song.name);
    let composer = trimmed(&song.author);
    note_song_losses(&song, losses);

    let tempos = measure_start_tempos(&song, losses);
    // The track the lyrics are sung by (1-based in the file; none set: the
    // first).
    let lyrics_track = usize::from(song.lyrics.track_choice).saturating_sub(1);
    let parts = song
        .tracks
        .iter()
        .enumerate()
        .map(|(index, track)| {
            let lyrics = (index == lyrics_track).then_some(&song.lyrics);
            let mut part = read_track(track, index, &song.measure_headers, &tempos, lyrics, losses);
            part.instrument.midi_program = midi_program(&song, track);
            // A drum track's notes are General MIDI drum keys.
            if track.percussion_track
                && let Some(first) = part.measures.first_mut()
            {
                first.attributes.clef = Some(Clef::Percussion);
            }
            part
        })
        .collect();
    if lyrics_track >= song.tracks.len() {
        losses.note_n("lyrics", lyric_line_count(&song.lyrics));
    }

    Ok(Score {
        pieces: Vec::new(),
        credits: Credits {
            subtitle: trimmed(&song.subtitle),
            lyricist: trimmed(&song.words),
            arranger: None,
            copyright: trimmed(&song.copyright),
        },
        title,
        composer,
        parts,
    })
}

/// The lyric lines with text.
fn lyric_line_count(lyrics: &Lyrics) -> usize {
    lyrics
        .lines
        .iter()
        .filter(|(_, _, text)| !text.trim().is_empty())
        .count()
}

/// The tempo each measure starts at, where it differs from the measure
/// before (the first measure's always): the song's tempo, then the tempo
/// changes on beats (of any track - a GP tempo change is global). The
/// model only changes tempo at measure starts, so a change after a
/// measure's first beat takes effect from the next measure.
fn measure_start_tempos(song: &GpSong, losses: &mut LossReport) -> Vec<Option<f32>> {
    let count = song
        .tracks
        .iter()
        .map(|t| t.measures.len())
        .max()
        .unwrap_or(0);
    let mut current = i32::from(song.tempo);
    let mut carried: Option<i32> = None;
    (0..count)
        .map(|m| {
            // (position in the measure, on its first beat, tempo)
            let mut changes: Vec<(i64, bool, i32)> = Vec::new();
            for track in &song.tracks {
                let Some(measure) = track.measures.get(m) else {
                    continue;
                };
                for voice in &measure.voices {
                    for (b, beat) in voice.beats.iter().enumerate() {
                        if let Some(tempo) = beat
                            .effect
                            .mix_table_change
                            .as_ref()
                            .and_then(|mtc| mtc.tempo.as_ref())
                            .filter(|t| t.value > 0)
                        {
                            changes.push((beat.start.unwrap_or(0), b == 0, i32::from(tempo.value)));
                        }
                    }
                }
            }
            losses.note_n(
                "tempo changes within a measure, moved to the next measure",
                changes.iter().filter(|c| !c.1).count(),
            );
            changes.sort_by_key(|&(start, first, _)| (!first, start));
            let at_start = changes.iter().filter(|c| c.1).map(|c| c.2).next_back();
            let tempo = at_start.or(carried.take()).unwrap_or(current);
            carried = changes.last().filter(|c| !c.1).map(|c| c.2);
            let changed = m == 0 || tempo != current;
            current = tempo;
            changed.then_some(tempo as f32)
        })
        .collect()
}

/// The General MIDI program of a track's channel; none for a drum track,
/// whose channel plays a drum kit instead.
fn midi_program(song: &GpSong, track: &guitarpro::Track) -> Option<u8> {
    if track.percussion_track {
        return None;
    }
    let program = song.channels.get(track.channel_index)?.instrument;
    u8::try_from(program).ok().filter(|&p| p <= 127)
}

/// What the song holds beyond its tracks' music that the model has no
/// place for: credits beyond title, subtitle, composer, lyricist and
/// copyright, notices, instrument transpositions (GP6/7), and the measure
/// headers' triplet feel, double coda/segno signs and (GP6/7) fermatas
/// (once per song, as the headers are shared by all tracks).
fn note_song_losses(song: &GpSong, losses: &mut LossReport) {
    let credits = [
        &song.artist,
        &song.album,
        &song.date,
        &song.writer,
        &song.transcriber,
    ];
    losses.note_n(
        "credits beyond title, subtitle, composer, lyricist and copyright",
        credits
            .iter()
            .filter(|s| !s.trim().is_empty() && s.trim() != song.author.trim())
            .count(),
    );
    let notices = [&song.instructions, &song.comments]
        .into_iter()
        .chain(&song.notice)
        .filter(|s| !s.trim().is_empty())
        .count();
    losses.note_n("notices", notices);
    losses.note_n(
        "instrument transpositions",
        song.tracks
            .iter()
            .filter(|t| t.transpose_chromatic != 0 || t.transpose_octave != 0)
            .count(),
    );

    let mut feel = TripletFeel::None;
    for header in &song.measure_headers {
        if header.triplet_feel != feel {
            feel = header.triplet_feel.clone();
            if feel != TripletFeel::None {
                losses.note("triplet feel markings");
            }
        }
        let doubles = header
            .directions
            .iter()
            .filter(|sign| is_double_sign(sign))
            .count();
        losses.note_n(
            "double codas and double segnos, read as single ones",
            doubles,
        );
        losses.note_n("fermatas", header.fermatas.len());
    }
}

/// GP5's "double coda" and "segno segno" signs, which read as their
/// single counterparts.
fn is_double_sign(sign: &DirectionSign) -> bool {
    matches!(
        sign,
        DirectionSign::DoubleCoda
            | DirectionSign::SegnoSegno
            | DirectionSign::DaCapoAlDoubleCoda
            | DirectionSign::DaSegnoAlDoubleCoda
            | DirectionSign::DaSegnoSegno
            | DirectionSign::DaSegnoSegnoAlCoda
            | DirectionSign::DaSegnoSegnoAlDoubleCoda
            | DirectionSign::DaSegnoSegnoAlFine
            | DirectionSign::DaDoubleCoda
    )
}

fn trimmed(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

/// The kinds of Guitar Pro file.
enum Version {
    Gp3,
    Gp4,
    Gp5,
    /// GP6: a compressed (`BCFZ`) or plain (`BCFS`) container.
    Gpx,
    /// GP7+: a ZIP archive.
    Gp7,
}

/// Classic GP3/4/5 files start with a length-prefixed version tag (e.g.
/// `"FICHIER GUITAR PRO v5.10"`); GP6 files with a `BCFZ`/`BCFS` magic, and
/// GP7+ files are ZIP archives.
fn detect_version(data: &[u8]) -> Option<Version> {
    if data.starts_with(b"BCFZ") || data.starts_with(b"BCFS") {
        return Some(Version::Gpx);
    }
    if data.starts_with(b"PK\x03\x04") {
        return Some(Version::Gp7);
    }
    let len = *data.first()? as usize;
    let tag = std::str::from_utf8(data.get(1..1 + len)?).ok()?;
    if tag.contains("v3") {
        Some(Version::Gp3)
    } else if tag.contains("v4") {
        Some(Version::Gp4)
    } else if tag.contains("v5") {
        Some(Version::Gp5)
    } else {
        None
    }
}

fn read_track(
    track: &guitarpro::Track,
    index: usize,
    headers: &[guitarpro::MeasureHeader],
    tempos: &[Option<f32>],
    lyrics: Option<&Lyrics>,
    losses: &mut LossReport,
) -> Part {
    let strings = &track.strings;

    // Each voice slot gets its own flat event stream (so a tie's "previous
    // note" reference stays valid across a measure boundary) plus a record
    // of how many events belonged to each measure, sliced out afterward.
    let voice_slots = track
        .measures
        .iter()
        .map(|m| m.voices.len())
        .max()
        .unwrap_or(0);
    let mut flat_events: Vec<Vec<Event>> = vec![Vec::new(); voice_slots];
    let mut boundaries: Vec<Vec<usize>> = vec![Vec::new(); voice_slots];
    let mut open_ties: Vec<HashMap<i8, (usize, Option<usize>)>> = vec![HashMap::new(); voice_slots];
    // The velocity each voice is currently playing at, so a dynamic is
    // only emitted where it changes (starting from Guitar Pro's default f,
    // which therefore never shows up as an explicit marking).
    let mut velocities: Vec<i16> = vec![DEFAULT_VELOCITY; voice_slots];
    // The events a hammer-on or pull-off (or legato slide) leads from, and
    // the ones a slide leads from, per voice.
    let mut hammers: Vec<Vec<usize>> = vec![Vec::new(); voice_slots];
    let mut slides: Vec<Vec<usize>> = vec![Vec::new(); voice_slots];
    // Every beat read, per voice.
    let mut beats: Vec<Vec<BeatRecord>> = vec![Vec::new(); voice_slots];
    // Each measure's beat texts.
    let mut directions: Vec<Vec<Direction>> = vec![Vec::new(); track.measures.len()];

    for (m, measure) in track.measures.iter().enumerate() {
        for slot in 0..voice_slots {
            if let Some(voice) = measure.voices.get(slot) {
                let mut position = 0.0;
                for beat in &voice.beats {
                    let mut state = VoiceState {
                        dead_notes: !track.percussion_track,
                        events: &mut flat_events[slot],
                        open_ties: &mut open_ties[slot],
                        velocity: &mut velocities[slot],
                        hammers: &mut hammers[slot],
                        slides: &mut slides[slot],
                        losses: &mut *losses,
                    };
                    read_beat(beat, strings, &mut state);
                    beats[slot].push(BeatRecord {
                        measure: m,
                        event: flat_events[slot].len() - 1,
                        sung: beat.status != BeatStatus::Rest && !beat.notes.is_empty(),
                        octave: beat.octave.clone(),
                    });
                    let text = beat.text.trim();
                    if !text.is_empty() {
                        directions[m].push(Direction {
                            position,
                            text: text.to_string(),
                            placement: Placement::Above,
                            staff: 0,
                        });
                    }
                    position += gp_duration_to_model(&beat.duration).quarter_length();
                }
            }
            boundaries[slot].push(flat_events[slot].len());
        }
    }
    for slot in 0..voice_slots {
        let events = &mut flat_events[slot];
        slurs_from_hammers(events, &hammers[slot], losses);
        ottavas_from_beats(events, &beats[slot]);
        glissandos_from_slides(events, &slides[slot], losses);
    }
    if let Some(lyrics) = lyrics {
        match (flat_events.first_mut(), beats.first()) {
            (Some(events), Some(beats)) => apply_lyrics(events, beats, lyrics, losses),
            _ => losses.note_n("lyrics", lyric_line_count(lyrics)),
        }
    }

    // GP5 always stores two voices per measure; a trailing voice that never
    // holds anything in this track isn't a real voice.
    let used_slots = (0..voice_slots)
        .rev()
        .find(|&slot| !flat_events[slot].is_empty())
        .map_or(voice_slots.min(1), |slot| slot + 1);

    let mut current_time: Option<TimeSignature> = None;
    let mut current_key: Option<KeySignature> = None;
    let mut measures = Vec::with_capacity(track.measures.len());
    let endings = endings_from_headers(headers);

    for (i, measure) in track.measures.iter().enumerate() {
        let time_signature = TimeSignature::new(
            measure.time_signature.numerator.max(1) as u8,
            measure.time_signature.denominator.value.max(1) as u8,
        );
        let key_signature = KeySignature {
            fifths: measure.key_signature.key,
            mode: if measure.key_signature.is_minor {
                Mode::Minor
            } else {
                Mode::Major
            },
        };

        let voices: Vec<Voice> = (0..used_slots)
            .map(|slot| {
                let start = if i == 0 { 0 } else { boundaries[slot][i - 1] };
                let end = boundaries[slot][i];
                Voice {
                    staff: 0,
                    number: (slot + 1) as u8,
                    events: flat_events[slot][start..end].to_vec(),
                }
            })
            .collect();
        let has_any_events = voices.iter().any(|v| !v.events.is_empty());
        let voices = if has_any_events {
            voices
        } else {
            vec![Voice {
                staff: 0,
                number: 1,
                events: vec![Event::Rest(Rest::new(Duration::new(NoteValue::Whole)))],
            }]
        };

        let changed = current_time != Some(time_signature) || current_key != Some(key_signature);
        let mut attributes = if changed {
            current_time = Some(time_signature);
            current_key = Some(key_signature);
            MeasureAttributes {
                lower_clefs: Vec::new(),
                time_signature: Some(time_signature),
                key_signature: Some(key_signature),
                clef: None,
                tempo: None,
            }
        } else {
            MeasureAttributes::default()
        };
        attributes.tempo = tempos
            .get(i)
            .copied()
            .flatten()
            .map(|bpm| scores_core::Tempo { bpm });

        let header = headers.get(i);
        let mut barline = header.map(barline_from_header).unwrap_or_default();
        barline.ending = endings.get(i).cloned().flatten();
        let mut directions = std::mem::take(&mut directions[i]);
        directions.sort_by(|a, b| a.position.total_cmp(&b.position));

        measures.push(Measure {
            directions,
            // A marker is every track's, like the other header marks.
            rehearsal_mark: header
                .and_then(|h| h.marker.as_ref())
                .and_then(|m| trimmed(&m.title)),
            clef_changes: Vec::new(),
            number: (i + 1) as u32,
            attributes,
            voices,
            barline,
            navigation: header
                .map(|h| {
                    let mut navigation: Vec<_> =
                        h.directions.iter().map(direction_to_navigation).collect();
                    // Signs that only differ in GP (e.g. Coda / Double Coda)
                    // collapse to the same navigation.
                    navigation.dedup();
                    navigation
                })
                .unwrap_or_default(),
        });
    }

    Part {
        // A drum track's strings carry no pitches.
        capo: u8::try_from(track.offset).unwrap_or(0),
        tuning: if track.percussion_track {
            Vec::new()
        } else {
            let mut strings = track.strings.clone();
            strings.sort_by_key(|&(number, _)| number);
            strings
                .iter()
                .map(|&(_, midi)| Pitch::from_midi_number(i32::from(midi), false))
                .collect()
        },
        staves: 1,
        // Only GP6/7 files have short names.
        short_name: trimmed(&track.short_name),
        id: format!("P{}", index + 1),
        name: trimmed(&track.name),
        measures,
        instrument: Default::default(),
    }
}

/// A beat as read: its measure, its (main) event in the voice's flat
/// stream, whether lyrics are sung on it (it has notes) and its ottava.
#[derive(Clone)]
struct BeatRecord {
    measure: usize,
    event: usize,
    sung: bool,
    octave: Octave,
}

/// Puts the song's lyric lines (verses 1-5) on the beats of the first
/// voice they're sung on: from the line's starting measure, one syllable
/// per beat with notes, skipping rests. Syllables beyond the voice's last
/// note are lost.
fn apply_lyrics(
    events: &mut [Event],
    beats: &[BeatRecord],
    lyrics: &Lyrics,
    losses: &mut LossReport,
) {
    for (line, &(_, start, ref text)) in lyrics.lines.iter().enumerate() {
        let verse = line as u8 + 1;
        let syllables = lyrics::to_lyrics(&lyrics::parse_line(text), verse);
        let start = usize::from(start).saturating_sub(1);
        let mut sung = beats.iter().filter(|b| b.measure >= start && b.sung);
        for syllable in syllables {
            let Some(beat) = sung.next() else {
                losses.note("lyric syllables beyond the last note");
                continue;
            };
            let Some(lyric) = syllable else {
                continue;
            };
            match first_note_mut(&mut events[beat.event]) {
                Some(note) => note.lyrics.push(lyric),
                // A beat whose notes are on no string reads as a rest.
                None => losses.note("lyrics"),
            }
        }
    }
}

/// Ottavas from the beats' octave marks: each run of beats under one mark
/// is an ottava from its first note to its last.
fn ottavas_from_beats(events: &mut [Event], beats: &[BeatRecord]) {
    let shift = |octave: &Octave| match octave {
        Octave::None => 0,
        Octave::Ottava => 1,
        Octave::Quindicesima => 2,
        Octave::OttavaBassa => -1,
        Octave::QuindicesimaBassa => -2,
    };
    // The open run's shift and its first and last note events.
    let mut open: Option<(i8, Option<(usize, usize)>)> = None;
    let close = |events: &mut [Event], run: Option<(i8, Option<(usize, usize)>)>| {
        if let Some((octaves, Some((first, last)))) = run {
            let kind = SpannerKind::Ottava(octaves);
            if let Some(note) = first_note_mut(&mut events[first]) {
                note.spanners.push(Spanner::start(kind.clone()));
            }
            if let Some(note) = first_note_mut(&mut events[last]) {
                note.spanners.push(Spanner::stop(kind));
            }
        }
    };
    for beat in beats {
        let octaves = shift(&beat.octave);
        if open.is_some_and(|(current, _)| current != octaves) {
            close(events, open.take());
        }
        if octaves == 0 {
            continue;
        }
        let run = open.get_or_insert((octaves, None));
        if !matches!(events[beat.event], Event::Rest(_)) {
            let first = run.1.map_or(beat.event, |(first, _)| first);
            run.1 = Some((first, beat.event));
        }
    }
    close(events, open);
}

/// `repeat_close >= 0` marks a repeat-end; the crate stores the number of
/// *repeats* there (the GP5 reader already subtracts one from the file's
/// play count, and the crate's own converters add it back), so the play
/// count is one more - floored at 2, since "repeat" implies at least a
/// second playthrough. Guitar Pro's only barline style beyond the implicit
/// ones is `double_bar`, a light-light double barline.
fn barline_from_header(header: &guitarpro::MeasureHeader) -> Barline {
    Barline {
        kind: if header.double_bar {
            BarlineType::LightLight
        } else {
            BarlineType::Regular
        },
        repeat_start: header.repeat_open,
        repeat_end: (header.repeat_close >= 0).then(|| (header.repeat_close as u32 + 1).max(2)),
        ending: None,
    }
}

/// Guitar Pro marks *every* measure under an ending bracket with the
/// bracket's `repeat_alternative` bitmask (bit N = ending N+1). Each run of
/// consecutive measures sharing a mask becomes one bracket on its first
/// measure, spanning the run. Guitar Pro draws no hook distinction, so the
/// bracket counts as closed when the run ends with a repeat-end (it leads
/// back) and open otherwise.
fn endings_from_headers(headers: &[guitarpro::MeasureHeader]) -> Vec<Option<Ending>> {
    let mut endings = vec![None; headers.len()];
    let mut i = 0;
    while i < headers.len() {
        let mask = headers[i].repeat_alternative;
        let mut end = i + 1;
        while end < headers.len() && headers[end].repeat_alternative == mask {
            end += 1;
        }
        if mask != 0 {
            endings[i] = Some(Ending {
                numbers: ending_numbers_from_bitmask(mask),
                measures: (end - i) as u32,
                closed: headers[end - 1].repeat_close >= 0,
            });
        }
        i = end;
    }
    endings
}

/// Per-voice-slot reading state carried from beat to beat.
struct VoiceState<'a> {
    /// Whether dead notes read as cross noteheads, and notes keep their
    /// string and fret: not on a drum track, where a cross is just a
    /// drum's notehead and frets are drum keys.
    dead_notes: bool,
    events: &'a mut Vec<Event>,
    open_ties: &'a mut HashMap<i8, (usize, Option<usize>)>,
    velocity: &'a mut i16,
    hammers: &'a mut Vec<usize>,
    slides: &'a mut Vec<usize>,
    losses: &'a mut LossReport,
}

fn read_beat(beat: &guitarpro::Beat, strings: &[(i8, i8)], state: &mut VoiceState) {
    note_beat_losses(beat, strings, state.losses);
    let duration = gp_duration_to_model(&beat.duration);
    let chord_symbol = beat.effect.chord.as_ref().and_then(chord_to_symbol);
    let events = &mut *state.events;

    if beat.status == BeatStatus::Rest || beat.notes.is_empty() {
        let mut rest = Rest::new(duration);
        rest.chord_symbol = chord_symbol;
        events.push(Event::Rest(rest));
        return;
    }

    let built: Vec<(i8, &guitarpro::Note, Note)> = beat
        .notes
        .iter()
        .filter_map(|gp_note| {
            let midi = note_midi_value(gp_note, strings)?;
            let mut note = Note::new(Pitch::from_midi_number(midi, false), duration, Tie::None);
            if state.dead_notes && matches!(gp_note.kind, NoteType::Dead) {
                note.notehead = Notehead::Cross;
            }
            apply_note_effect(&mut note, gp_note, beat);
            if state.dead_notes {
                note.tab = Some(TabPosition {
                    string: u8::try_from(gp_note.string).ok()?,
                    fret: u8::try_from(gp_note.value).ok()?,
                });
            }
            Some((gp_note.string, gp_note, note))
        })
        .collect();

    if built.is_empty() {
        let mut rest = Rest::new(duration);
        rest.chord_symbol = chord_symbol;
        events.push(Event::Rest(rest));
        return;
    }

    // A Guitar Pro grace note is an effect on the note it leads into (same
    // string, its own fret); ours is a separate, timeless event before it.
    let grace_notes: Vec<Note> = beat
        .notes
        .iter()
        .filter_map(|gp_note| {
            let grace = gp_note.effect.grace.as_ref()?;
            let tuning = strings
                .get(usize::try_from(gp_note.string).ok()?.checked_sub(1)?)?
                .1;
            let midi = i32::from(grace.fret.max(0)) + i32::from(tuning);
            let mut note = Note::new(
                Pitch::from_midi_number(midi, false),
                grace_duration_to_model(grace.duration),
                Tie::None,
            );
            note.grace = true;
            if state.dead_notes && grace.is_dead {
                note.notehead = Notehead::Cross;
            }
            Some(note)
        })
        .collect();
    match grace_notes.len() {
        0 => {}
        1 => events.push(Event::Note(grace_notes.into_iter().next().unwrap())),
        _ => events.push(Event::Chord(grace_notes)),
    }

    let event_index = events.len();
    let is_chord = built.len() > 1;
    let mut notes_only: Vec<Note> = built.iter().map(|(_, _, n)| n.clone()).collect();

    // Tied continuations just sustain the previous note, so they don't
    // establish a new dynamic level.
    let velocity = built
        .iter()
        .filter(|(_, gp_note, _)| !matches!(gp_note.kind, NoteType::Tie))
        .map(|(_, gp_note, _)| quantize_velocity(gp_note.velocity))
        .max();
    if let Some(velocity) = velocity
        && velocity != *state.velocity
    {
        *state.velocity = velocity;
        notes_only[0].dynamic = Some(velocity_to_dynamic(velocity));
    }
    apply_beat_effect(&mut notes_only[0], beat);

    let mut event = if is_chord {
        Event::Chord(notes_only)
    } else {
        Event::Note(notes_only.into_iter().next().unwrap())
    };
    event.set_chord_symbol(chord_symbol);
    events.push(event);
    // A legato slide is slurred to the note it slides to, as a hammer-on.
    let slides = |kind: SlideType| {
        built
            .iter()
            .any(|(_, gp_note, _)| gp_note.effect.slides.contains(&kind))
    };
    let legato = slides(SlideType::LegatoSlideTo);
    if legato || built.iter().any(|(_, gp_note, _)| gp_note.effect.hammer) {
        state.hammers.push(event_index);
    }
    if legato || slides(SlideType::ShiftSlideTo) {
        state.slides.push(event_index);
    }

    for (slot, (string, gp_note, _)) in built.iter().enumerate() {
        let chord_slot = is_chord.then_some(slot);
        if matches!(gp_note.kind, NoteType::Tie) {
            if let Some(previous) = state.open_ties.get(string).copied() {
                let previous_tie = tie_mut(events, previous);
                *previous_tie = if *previous_tie == Tie::Stop {
                    Tie::StartStop
                } else {
                    Tie::Start
                };
            }
            *tie_mut(events, (event_index, chord_slot)) = Tie::Stop;
        }
        state.open_ties.insert(*string, (event_index, chord_slot));
    }
}

/// What a beat holds that reading drops or approximates: beat effects and
/// text the model has no place for, and the guitar techniques on its
/// notes (and their grace notes) with no equivalent.
fn note_beat_losses(beat: &guitarpro::Beat, strings: &[(i8, i8)], losses: &mut LossReport) {
    if beat.duration.value > 64 {
        losses.note("128th notes, read as 64ths");
    }
    let effect = &beat.effect;
    if let Some(chord) = &effect.chord {
        if chord_to_symbol(chord).is_none() {
            losses.note("chord diagrams without a name");
        } else if chord.strings.iter().any(|&fret| fret >= 0) {
            losses.note("chord diagrams, read as chord symbols");
        }
    }
    if effect.has_rasgueado {
        losses.note("rasgueados");
    }
    if effect.fade_in {
        losses.note("fade-ins");
    }
    if effect.tremolo_bar.is_some() {
        losses.note("tremolo bar effects");
    }
    if effect.slap_effect != SlapEffect::None {
        losses.note("tapping, slapping and popping");
    }
    if effect
        .mix_table_change
        .as_ref()
        .is_some_and(|mtc| mtc.instrument.is_some())
    {
        losses.note("instrument changes");
    }
    if beat.status == BeatStatus::Rest {
        return;
    }
    for note in &beat.notes {
        if note_midi_value(note, strings).is_none() {
            losses.note("notes on no string of their track");
            continue;
        }
        let effect = &note.effect;
        if effect.bend.is_some() {
            losses.note("bends");
        }
        if effect
            .harmonic
            .as_ref()
            .is_some_and(|h| h.kind != HarmonicType::Natural)
        {
            losses.note("harmonics other than natural ones");
        }
        if effect.palm_mute {
            losses.note("palm mutes");
        }
        if effect.let_ring {
            losses.note("let ring marks");
        }
        if effect.ghost_note {
            losses.note("ghost notes");
        }
        if matches!(effect.left_hand_finger, Fingering::Unknown(_)) {
            losses.note("fingerings");
        }
        if effect.right_hand_finger != Fingering::Open {
            losses.note("right-hand fingerings");
        }
        if effect
            .ornament
            .as_ref()
            .is_some_and(|o| !o.trim().is_empty() && ornament_from_name(o).is_none())
        {
            losses.note("ornaments");
        }
        if let Some(grace) = &effect.grace
            && grace.transition != GraceEffectTransition::None
        {
            losses.note("grace note slides, bends and hammer-ons");
        }
    }
}

/// Maps the note-effect flags this crate models onto our vocabulary:
/// accents/staccato directly, the four "slide in/out" flavours as the jazz
/// articulations they're notated as (scoop/plop/doit/falloff), trill,
/// tremolo picking (as tremolo slashes), vibrato (as a wavy line), GP6/7's
/// named ornaments, left-hand fingerings and natural harmonics.
/// `bend`/other harmonics/`palm_mute`/`let_ring`/`ghost_note`/right-hand
/// fingerings are guitar-specific techniques with no equivalent here and
/// are left unmapped. Grace notes are handled by the caller, since they
/// become events of their own, and shift and legato slides too, since
/// they lead to the next note.
fn apply_note_effect(note: &mut Note, gp_note: &guitarpro::Note, beat: &guitarpro::Beat) {
    let effect = &gp_note.effect;
    if effect.accentuated_note {
        note.articulations.push(Articulation::Accent);
    }
    if effect.heavy_accentuated_note {
        note.articulations.push(Articulation::StrongAccent);
    }
    if effect.staccato {
        note.articulations.push(Articulation::Staccato);
    }
    for slide in &effect.slides {
        let articulation = match slide {
            SlideType::IntoFromBelow => Articulation::Scoop,
            SlideType::IntoFromAbove => Articulation::Plop,
            SlideType::OutUpWards => Articulation::Doit,
            SlideType::OutDownwards => Articulation::Falloff,
            _ => continue,
        };
        note.articulations.push(articulation);
    }
    if effect.trill.is_some() {
        note.ornaments.push(Ornament::TrillMark);
    }
    if let Some(tremolo) = &effect.tremolo_picking {
        note.ornaments
            .push(Ornament::Tremolo(tremolo_marks_from_speed(
                tremolo.duration.value,
            )));
    }
    if effect.vibrato || beat.effect.vibrato {
        note.ornaments.push(Ornament::WavyLine);
    }
    if let Some(ornament) = effect.ornament.as_deref().and_then(ornament_from_name) {
        note.ornaments.push(ornament);
    }
    let finger = match effect.left_hand_finger {
        Fingering::Thumb => Some(0),
        Fingering::Index => Some(1),
        Fingering::Middle => Some(2),
        Fingering::Annular => Some(3),
        Fingering::Little => Some(4),
        Fingering::Open | Fingering::Unknown(_) => None,
    };
    note.technical.extend(finger.map(Technical::Fingering));
    if effect
        .harmonic
        .as_ref()
        .is_some_and(|h| h.kind == HarmonicType::Natural)
    {
        note.technical.push(Technical::Harmonic);
    }
}

/// GP6/7's named ornaments: an upper mordent is the model's inverted one.
fn ornament_from_name(name: &str) -> Option<Ornament> {
    Some(match name.trim() {
        "UpperMordent" => Ornament::InvertedMordent,
        "LowerMordent" => Ornament::Mordent,
        "Turn" => Ornament::Turn,
        "InvertedTurn" => Ornament::InvertedTurn,
        _ => return None,
    })
}

/// A beat's marks on its (first) note: a strum as a rolled chord (a
/// downstroke goes from the lowest string up, so it rolls upwards), and a
/// pick stroke as the bowing mark it is drawn with.
fn apply_beat_effect(note: &mut Note, beat: &guitarpro::Beat) {
    note.arpeggio = match beat.effect.stroke.direction {
        BeatStrokeDirection::Down => Some(Arpeggio::Up),
        BeatStrokeDirection::Up => Some(Arpeggio::Down),
        BeatStrokeDirection::None => None,
    };
    match beat.effect.pick_stroke {
        BeatStrokeDirection::Down => note.technical.push(Technical::DownBow),
        BeatStrokeDirection::Up => note.technical.push(Technical::UpBow),
        BeatStrokeDirection::None => {}
    }
}

fn tie_mut(events: &mut [Event], (event_index, chord_slot): (usize, Option<usize>)) -> &mut Tie {
    match &mut events[event_index] {
        Event::Note(n) => &mut n.tie,
        Event::Chord(notes) => {
            &mut notes[chord_slot.expect("chord slot required for Event::Chord")].tie
        }
        Event::Rest(_) => unreachable!("ties are only ever recorded for Note/Chord events"),
    }
}

/// Slurs from hammer-ons and pull-offs: each leads from its note to the
/// next one (grace notes skipped), and a run of them is one slur, from the
/// first note to the last. One leading into a rest or the voice's end has
/// no note to land on and is dropped. A chord's slur is on its first note.
fn slurs_from_hammers(events: &mut [Event], hammers: &[usize], losses: &mut LossReport) {
    let target = |events: &[Event], from: usize| {
        events
            .iter()
            .enumerate()
            .skip(from + 1)
            .find(|(_, e)| !is_grace(e))
            .filter(|(_, e)| !matches!(e, Event::Rest(_)))
            .map(|(i, _)| i)
    };
    let mut start: Option<usize> = None;
    for (k, &from) in hammers.iter().enumerate() {
        let Some(to) = target(events, from) else {
            losses.note("hammer-ons and pull-offs into a rest");
            start = None;
            continue;
        };
        let start_at = *start.get_or_insert(from);
        // The run goes on if the note landed on leads on itself.
        if hammers.get(k + 1) == Some(&to) {
            continue;
        }
        start = None;
        let mut mark = |i: usize, starts: bool| {
            if let Some(note) = first_note_mut(&mut events[i]) {
                note.slur =
                    Slur::from_flags(note.slur.starts() || starts, note.slur.stops() || !starts);
            }
        };
        mark(start_at, true);
        mark(to, false);
    }
}

/// Glissandos from shift and legato slides: each leads from its note to
/// the next one (grace notes skipped). One leading into a rest or the
/// voice's end has no note to land on and is dropped.
fn glissandos_from_slides(events: &mut [Event], slides: &[usize], losses: &mut LossReport) {
    let kind = SpannerKind::Glissando { wavy: false };
    for &from in slides {
        let to = events
            .iter()
            .enumerate()
            .skip(from + 1)
            .find(|(_, e)| !is_grace(e))
            .filter(|(_, e)| !matches!(e, Event::Rest(_)))
            .map(|(i, _)| i);
        let Some(to) = to else {
            losses.note("slides into a rest");
            continue;
        };
        if let Some(note) = first_note_mut(&mut events[from]) {
            note.spanners.push(Spanner::start(kind.clone()));
        }
        if let Some(note) = first_note_mut(&mut events[to]) {
            note.spanners.push(Spanner::stop(kind.clone()));
        }
    }
}

fn is_grace(event: &Event) -> bool {
    match event {
        Event::Note(n) => n.grace,
        Event::Chord(notes) => notes.iter().all(|n| n.grace),
        Event::Rest(_) => false,
    }
}

fn first_note_mut(event: &mut Event) -> Option<&mut Note> {
    match event {
        Event::Note(n) => Some(n),
        Event::Chord(notes) => notes.first_mut(),
        Event::Rest(_) => None,
    }
}
