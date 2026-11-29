//! Reads real `.fnf` files and checks that every voice of every measure
//! adds up to no more than the measure's length. Where Forte's own MIDI
//! export sits next to a file (same name, `.mid`), the notes' pitches and
//! start times - repeats played out - are compared with its note-ons too. The files
//! aren't part of the repo, so the test is ignored by default: point
//! `FNF_SAMPLES_DIR` at a directory of `.fnf` files (searched recursively)
//! and run
//! `cargo test -p scores-format-forte --test corpus -- --ignored --nocapture`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use scores_core::{Event, FormatReader, Score, Tie, TimeSignature, playback_order};
use scores_format_forte::ForteFormat;

fn fnf_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            fnf_files(&path, out);
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("fnf"))
        {
            out.push(path);
        }
    }
}

/// Every struck note as (start in 48ths of a quarter, MIDI pitch) with its
/// count, in playback order. Tied-to notes aren't struck.
fn onsets(score: &Score) -> BTreeMap<(i64, i32), usize> {
    let mut out = BTreeMap::new();
    let Some(first) = score.parts.first() else {
        return out;
    };
    let order = playback_order(&first.measures);
    for part in &score.parts {
        let mut start: f64 = 0.0;
        let mut time = TimeSignature::default();
        let mut times = Vec::new();
        for measure in &part.measures {
            time = measure.attributes.time_signature.unwrap_or(time);
            times.push(time);
        }
        for &i in &order {
            let measure = &part.measures[i];
            let mut longest: f64 = 0.0;
            for voice in &measure.voices {
                let mut t = start;
                for event in &voice.events {
                    let notes = match event {
                        Event::Note(n) => std::slice::from_ref(n),
                        Event::Chord(notes) => notes.as_slice(),
                        Event::Rest(_) => &[],
                    };
                    for note in notes
                        .iter()
                        .filter(|n| !matches!(n.tie, Tie::Stop | Tie::StartStop))
                    {
                        let key = ((t * 48.0).round() as i64, note.pitch.to_midi_number());
                        *out.entry(key).or_insert(0) += 1;
                    }
                    t += event.duration().quarter_length();
                }
                longest = longest.max(t - start);
            }
            // A pickup measure is shorter than its time signature.
            let nominal = times[i].beats as f64 * 4.0 / times[i].beat_type as f64;
            start += if i == 0 && longest > 0.0 {
                longest.min(nominal)
            } else {
                nominal
            };
        }
    }
    out
}

/// A MIDI file's note-ons, keyed like [`onsets`].
fn note_ons(bytes: &[u8]) -> BTreeMap<(i64, i32), usize> {
    let smf = midly::Smf::parse(bytes).unwrap();
    let midly::Timing::Metrical(ppq) = smf.header.timing else {
        panic!("timecode MIDI file");
    };
    let mut out = BTreeMap::new();
    for track in &smf.tracks {
        let mut tick = 0u64;
        for event in track {
            tick += event.delta.as_int() as u64;
            if let midly::TrackEventKind::Midi {
                message: midly::MidiMessage::NoteOn { key, vel },
                ..
            } = event.kind
                && vel > 0
            {
                let t = (tick as f64 * 48.0 / ppq.as_int() as f64).round() as i64;
                *out.entry((t, key.as_int() as i32)).or_insert(0) += 1;
            }
        }
    }
    out
}

#[test]
#[ignore]
fn reads_real_files() {
    let dir =
        std::env::var("FNF_SAMPLES_DIR").expect("set FNF_SAMPLES_DIR to a directory of .fnf files");
    let mut files = Vec::new();
    fnf_files(Path::new(&dir), &mut files);
    files.sort();
    assert!(!files.is_empty(), "no .fnf files under {dir}");
    let mut failures = Vec::new();
    let (mut measures, mut overfull, mut mismatched) = (0, 0, 0);
    for path in &files {
        let score = match ForteFormat.read(&std::fs::read(path).unwrap()) {
            Ok(score) => score,
            Err(e) => {
                failures.push(format!("{}: {e}", path.display()));
                continue;
            }
        };
        println!(
            "{}: {} part(s), {} measure(s)",
            path.display(),
            score.parts.len(),
            score.parts.first().map_or(0, |p| p.measures.len())
        );
        for part in &score.parts {
            let mut time = TimeSignature::default();
            for measure in &part.measures {
                measures += 1;
                time = measure.attributes.time_signature.unwrap_or(time);
                let length = time.beats as f64 * 4.0 / time.beat_type as f64;
                for voice in &measure.voices {
                    let filled: f64 = voice
                        .events
                        .iter()
                        .map(|e| e.duration().quarter_length())
                        .sum();
                    if filled > length + 1e-3 {
                        overfull += 1;
                        println!(
                            "  overfull: part {} measure {} voice {}: {filled} > {length}",
                            part.id, measure.number, voice.number
                        );
                    }
                }
            }
        }
        let midi_path = path.with_extension("mid");
        if let Ok(bytes) = std::fs::read(&midi_path) {
            let (ours, theirs) = (onsets(&score), note_ons(&bytes));
            let total: usize = theirs.values().sum();
            let matched: usize = theirs
                .iter()
                .map(|(k, n)| (*n).min(ours.get(k).copied().unwrap_or(0)))
                .sum();
            println!("  MIDI export: {matched}/{total} notes match");
            if matched < total {
                mismatched += 1;
                let missing: Vec<_> = theirs
                    .iter()
                    .filter(|(k, n)| ours.get(k).copied().unwrap_or(0) < **n)
                    .take(5)
                    .map(|((t, p), _)| (*t as f64 / 48.0, *p))
                    .collect();
                println!("  first missing (quarter, pitch): {missing:?}");
            }
        }
    }
    println!(
        "{} file(s), {measures} measure(s), {overfull} overfull voice(s), {mismatched} file(s) differing from their MIDI export",
        files.len()
    );
    assert!(
        failures.is_empty(),
        "unreadable files:\n{}",
        failures.join("\n")
    );
    assert_eq!(overfull, 0, "voices longer than their measure");
}
