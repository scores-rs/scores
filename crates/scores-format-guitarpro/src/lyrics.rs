//! Guitar Pro's lyric lines: one text per verse, its syllables sung one per
//! beat (rests skipped) of a track's first voice from a starting measure on.
//!
//! In the text, whitespace separates words, a hyphen ends a syllable that
//! its word goes on from (`Hel-lo`), `+` joins words sung on one beat
//! (`a+las`), trailing underscores hold a syllable over the next beats, and
//! `[...]` is a comment that isn't sung.

use scores_core::{Lyric, Syllabic};

/// One beat's place in a lyric line: a syllable, or none (the beat is
/// passed over).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Syllable {
    pub text: String,
    /// A hyphen follows: its word goes on.
    pub continues: bool,
    /// Held over the following beats.
    pub extend: bool,
}

/// A lyric line's syllables, one per beat.
pub(crate) fn parse_line(text: &str) -> Vec<Option<Syllable>> {
    let mut out: Vec<Option<Syllable>> = Vec::new();
    for word in strip_comments(text).split_whitespace() {
        for (piece, continues) in split_syllables(word) {
            let joined = piece.replace('+', " ");
            let held = joined.trim_end_matches('_');
            let extend = held.len() != joined.len();
            let text = held.trim();
            if text.is_empty() {
                // A beat passed over, or (all underscores) one the syllable
                // before is held over.
                if extend && let Some(Some(previous)) = out.iter_mut().rev().find(|s| s.is_some()) {
                    previous.extend = true;
                }
                out.push(None);
                continue;
            }
            out.push(Some(Syllable {
                text: text.to_string(),
                continues,
                extend,
            }));
        }
    }
    while out.last().is_some_and(Option::is_none) {
        out.pop();
    }
    out
}

/// `text` without its `[...]` comments.
fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut depth = 0usize;
    for c in text.chars() {
        match c {
            '[' => depth += 1,
            ']' if depth > 0 => {
                depth -= 1;
                // Keep words on either side apart.
                out.push(' ');
            }
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

/// A word's syllables, each with whether a hyphen followed it.
fn split_syllables(word: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut chars = word.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '-' {
            current.push(c);
            continue;
        }
        while chars.peek() == Some(&'-') {
            chars.next();
        }
        out.push((std::mem::take(&mut current), true));
    }
    if !current.is_empty() {
        out.push((current, false));
    }
    out
}

/// The model's syllables of a parsed line, verse `verse`, by beat.
pub(crate) fn to_lyrics(line: &[Option<Syllable>], verse: u8) -> Vec<Option<Lyric>> {
    let mut previous_continues = false;
    line.iter()
        .map(|syllable| {
            let syllable = syllable.as_ref()?;
            let syllabic = Syllabic::after(previous_continues, syllable.continues);
            previous_continues = syllable.continues;
            Some(Lyric {
                verse,
                text: syllable.text.clone(),
                syllabic,
                extend: syllable.extend,
                label: None,
            })
        })
        .collect()
}

/// A lyric line from its syllables by beat (`None`: a beat passed over).
pub(crate) fn format_line(syllables: &[Option<&Lyric>]) -> String {
    let mut out = String::new();
    // Whether the last syllable written is held, and whether its word
    // goes on (then the next syllable follows its hyphen directly).
    let mut held = false;
    let mut joined = false;
    for syllable in syllables {
        match syllable {
            Some(lyric) => {
                if !out.is_empty() && !joined {
                    out.push(' ');
                }
                let text: String = lyric
                    .text
                    .trim()
                    .chars()
                    .map(|c| if c.is_whitespace() { '+' } else { c })
                    .collect();
                out.push_str(if text.is_empty() { "+" } else { &text });
                // Underscores before the hyphen, which ends the syllable.
                if lyric.extend {
                    out.push('_');
                }
                let continues = lyric.syllabic.continues();
                if continues {
                    out.push('-');
                }
                held = lyric.extend;
                joined = continues;
            }
            None => {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push(if held { '_' } else { '+' });
                joined = false;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(line: &str) -> Vec<Option<(String, bool, bool)>> {
        parse_line(line)
            .into_iter()
            .map(|s| s.map(|s| (s.text, s.continues, s.extend)))
            .collect()
    }

    #[test]
    fn parses_guitar_pro_lyric_syntax() {
        let s = |t: &str, c, e| Some((t.to_string(), c, e));
        assert_eq!(
            texts("Hel-lo [chorus] a+las love_ _ + end"),
            vec![
                s("Hel", true, false),
                s("lo", false, false),
                s("a las", false, false),
                s("love", false, true),
                None,
                None,
                s("end", false, false),
            ]
        );
        assert_eq!(
            texts("  la\r\nla  + "),
            vec![s("la", false, false), s("la", false, false)]
        );
    }

    #[test]
    fn formats_what_it_parses() {
        let lyric = |text: &str, syllabic, extend| Lyric {
            verse: 1,
            text: text.to_string(),
            syllabic,
            extend,
            label: None,
        };
        let line = [
            lyric("Hel", Syllabic::Begin, false),
            lyric("lo", Syllabic::End, true),
            lyric("my dear", Syllabic::Single, false),
        ];
        let by_beat = [Some(&line[0]), Some(&line[1]), None, None, Some(&line[2])];
        let text = format_line(&by_beat);
        assert_eq!(text, "Hel-lo_ _ _ my+dear");
        let back = to_lyrics(&parse_line(&text), 1);
        let expected: Vec<Option<Lyric>> = by_beat.iter().map(|l| l.cloned()).collect();
        assert_eq!(back, expected);
    }
}
