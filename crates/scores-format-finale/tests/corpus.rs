//! Reads real `.musx` files and checks that every voice of every measure
//! adds up to no more than the measure's length (tuplets and dots
//! included). The files aren't part of the repo, so the test is ignored by
//! default: point `MUSX_SAMPLES_DIR` at a directory of `.musx` (or
//! `.enigmaxml`) files
//! (searched recursively) and run
//! `cargo test -p scores-format-finale --test corpus -- --ignored --nocapture`.

use std::path::{Path, PathBuf};

use scores_core::{
    Articulation, Dynamic, Event, FormatReader, Note, Score, Slur, Tie, TimeSignature, Wedge,
};
use scores_format_finale::FinaleFormat;

fn musx_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            musx_files(&path, out);
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("musx") || e.eq_ignore_ascii_case("enigmaxml"))
        {
            out.push(path);
        }
    }
}

/// Files that overfill a measure in Finale itself.
const KNOWN_OVERFULL: &[&str] = &[
    // An unfinished triplet: two of its three notes, after a full beat.
    "incomplete_tuplet",
];

#[test]
#[ignore]
fn reads_real_files() {
    let dir = std::env::var("MUSX_SAMPLES_DIR")
        .expect("set MUSX_SAMPLES_DIR to a directory of .musx files");
    let mut files = Vec::new();
    musx_files(Path::new(&dir), &mut files);
    files.sort();
    assert!(!files.is_empty(), "no .musx/.enigmaxml files under {dir}");
    let mut failures = Vec::new();
    let (mut measures, mut overfull) = (0, 0);
    for path in &files {
        let score = match FinaleFormat.read(&std::fs::read(path).unwrap()) {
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
                        .filter(|e| !matches!(e, scores_core::Event::Note(n) if n.grace))
                        .filter(|e| match e {
                            scores_core::Event::Chord(notes) => !notes[0].grace,
                            _ => true,
                        })
                        .map(|e| e.duration().quarter_length())
                        .sum();
                    let known = path
                        .file_stem()
                        .is_some_and(|stem| KNOWN_OVERFULL.iter().any(|k| stem == *k));
                    if filled > length + 1e-6 && !known {
                        overfull += 1;
                        println!(
                            "  overfull: part {} measure {} voice {}: {filled} > {length}",
                            part.id, measure.number, voice.number
                        );
                    }
                }
            }
        }
    }
    println!(
        "{} file(s), {measures} measure(s), {overfull} overfull voice(s)",
        files.len()
    );
    assert!(
        failures.is_empty(),
        "unreadable files:\n{}",
        failures.join("\n")
    );
    assert_eq!(overfull, 0, "voices longer than their measure");
}

/// Every note that carries a marking, as (part, measure, voice, event, note).
fn marked(score: &Score) -> Vec<(usize, u32, u8, usize, &Note)> {
    let mut out = Vec::new();
    for (p, part) in score.parts.iter().enumerate() {
        for measure in &part.measures {
            for voice in &measure.voices {
                for (i, event) in voice.events.iter().enumerate() {
                    let notes: &[Note] = match event {
                        Event::Note(n) => std::slice::from_ref(n),
                        Event::Chord(notes) => notes,
                        Event::Rest(_) => &[],
                    };
                    for note in notes {
                        out.push((p, measure.number, voice.number, i, note));
                    }
                }
            }
        }
    }
    out
}

/// Markings in musxdom's test documents (github.com/rpatters1/musxdom,
/// `tests/data`), several of which label their own cases. Point
/// `MUSXDOM_TEST_DATA` at that directory and run
/// `cargo test -p scores-format-finale --test corpus -- --ignored`.
#[test]
#[ignore]
fn reads_markings_in_musxdom_samples() {
    let dir = std::env::var("MUSXDOM_TEST_DATA")
        .expect("set MUSXDOM_TEST_DATA to musxdom's tests/data directory");
    let read = |name: &str| {
        let path = Path::new(&dir).join(format!("{name}.enigmaxml"));
        FinaleFormat.read(&std::fs::read(path).unwrap()).unwrap()
    };
    let slurs = |score: &Score| {
        marked(score)
            .into_iter()
            .filter(|(.., n)| n.slur != Slur::None)
            .map(|(_, m, _, e, n)| (m, e, n.slur))
            .collect::<Vec<_>>()
    };

    // An entry-attached and a beat-attached slur stay slurs; l.v. and
    // tie-end stand-ins are dropped, arpeggiated ties become ties.
    let score = read("slur_ties");
    assert_eq!(
        slurs(&score),
        vec![
            (1, 2, Slur::Start),
            (1, 3, Slur::Stop),
            (4, 1, Slur::Start),
            (4, 2, Slur::Stop)
        ]
    );
    let score = read("tie_across_gap");
    assert!(slurs(&score).is_empty());
    let tied = marked(&score)
        .into_iter()
        .filter(|(.., n)| n.tie != Tie::None)
        .count();
    assert!(tied >= 10, "arpeggiated ties: {tied} tied notes");

    let score = read("v1v2Ties2");
    let notes = marked(&score);
    assert!(
        notes
            .iter()
            .any(|(.., n)| n.dynamic == Some(Dynamic::Other("ffz".into())))
    );
    let staccatos = notes
        .iter()
        .filter(|(.., n)| n.articulations.contains(&Articulation::Staccato))
        .count();
    assert_eq!(staccatos, 3);

    // Legacy Maestro dynamics, pp stored as MacRoman 'π'.
    let dynamics: Vec<_> = marked(&read("exprlayers"))
        .into_iter()
        .filter_map(|(.., n)| n.dynamic.clone())
        .collect();
    assert_eq!(dynamics, vec![Dynamic::P, Dynamic::Pp]);

    let wedges = marked(&read("beatchart_splitpoint"))
        .into_iter()
        .filter(|(.., n)| n.wedge == Some(Wedge::CrescendoStart))
        .count();
    assert_eq!(wedges, 5);
    // Hairpins running backwards are invalid.
    assert!(
        marked(&read("backward_smart_shapes"))
            .iter()
            .all(|(.., n)| n.wedge.is_none())
    );
    assert!(slurs(&read("lvslurs")).is_empty());
}
