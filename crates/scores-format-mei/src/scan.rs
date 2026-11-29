//! Finds what [`mei_scores`] leaves out of its document model, straight in
//! the XML: it looks through elements it doesn't model (`<slur>`, `<syl>`,
//! `<tempo>`, ...) and attributes it doesn't read (`@accid`, `@slur`), so
//! they never reach the reader. Layout (`<pb>`, `<sb>`, beams, stems) and
//! elements the backend does model aren't counted.

use scores_core::LossReport;

/// One start tag: its local name and attributes.
struct Tag<'a> {
    name: &'a str,
    attributes: Vec<(&'a str, &'a str)>,
}

impl Tag<'_> {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| *value)
    }
}

/// An open element: its name and, for a `<staffDef>`, whether a `<label>`
/// child repeats what its `@label` already says.
struct Open<'a> {
    name: &'a str,
    /// `<staffDef>`: has `@label`.
    has_label: bool,
}

/// A `<note>` being read, for accidentals that only `@accid.ges` would carry.
#[derive(Default)]
struct NoteAccid {
    gestural: bool,
    written: bool,
}

/// Notes everything in `text` that the reader can't see.
pub(crate) fn unread_elements(text: &str, losses: &mut LossReport) {
    let mut stack: Vec<Open> = Vec::new();
    let mut note: Option<NoteAccid> = None;
    // `<title>`/`<composer>` in `<meiHead>` outside another one.
    let (mut titles, mut composers) = (0, 0);
    // `<persName role="composer">`, read only as `<composer>`.
    let mut role_composers = 0;

    let mut rest = text;
    while let Some(start) = rest.find('<') {
        rest = &rest[start..];
        // Comments, processing instructions, CDATA and declarations.
        let skip_to = |rest: &str, end: &str| rest.find(end).map(|i| i + end.len());
        let skipped = if rest.starts_with("<!--") {
            skip_to(rest, "-->")
        } else if rest.starts_with("<![CDATA[") {
            skip_to(rest, "]]>")
        } else if rest.starts_with("<?") {
            skip_to(rest, "?>")
        } else if rest.starts_with("<!") {
            skip_to(rest, ">")
        } else {
            None
        };
        if let Some(len) = skipped {
            rest = &rest[len..];
            continue;
        }
        let Some((tag, len)) = tag_end(rest) else {
            break;
        };
        let body = &tag[1..tag.len() - 1];
        rest = &rest[len..];

        if let Some(name) = body.strip_prefix('/') {
            let name = local_name(name.trim());
            if name == "note"
                && let Some(accid) = note.take()
                && accid.written
                && !accid.gestural
            {
                losses.note("accidentals");
            }
            if let Some(index) = stack.iter().rposition(|open| open.name == name) {
                stack.truncate(index);
            }
            continue;
        }
        let self_closing = body.ends_with('/');
        let tag = parse_tag(body.trim_end_matches('/'));
        let parent = stack.last().map(|open| open.name);
        let within = |name: &str| stack.iter().any(|open| open.name == name);

        if within("meiHead") {
            match tag.name {
                "title" if !within("title") => titles += 1,
                "composer" if !within("composer") => composers += 1,
                "lyricist" => losses.note("lyricists"),
                "arranger" => losses.note("arrangers"),
                "librettist" => losses.note("librettists"),
                "useRestrict" => losses.note("copyright notices"),
                "persName" | "corpName" if !within("composer") => {
                    match tag.attr("role").map(str::to_lowercase).as_deref() {
                        Some("composer") => role_composers += 1,
                        Some("lyricist") => losses.note("lyricists"),
                        Some("arranger") => losses.note("arrangers"),
                        Some("librettist") => losses.note("librettists"),
                        _ => {}
                    }
                }
                _ => {}
            }
        } else if within("music") {
            music_element(&tag, parent, &stack, &mut note, losses);
        }

        if self_closing {
            if tag.name == "note"
                && let Some(accid) = note.take()
                && accid.written
                && !accid.gestural
            {
                losses.note("accidentals");
            }
        } else {
            stack.push(Open {
                name: tag.name,
                has_label: tag.attr("label").is_some(),
            });
        }
    }

    // All of them are read, run together into one.
    losses.note_n("extra titles, merged into the title", titles.max(1) - 1);
    losses.note_n("extra composers, merged into one", composers.max(1) - 1);
    if composers == 0 {
        losses.note_n("composers", role_composers);
    }
}

/// Checks one element inside `<music>`.
fn music_element(
    tag: &Tag,
    parent: Option<&str>,
    stack: &[Open],
    note: &mut Option<NoteAccid>,
    losses: &mut LossReport,
) {
    let within = |name: &str| stack.iter().any(|open| open.name == name);
    let in_def = matches!(parent, Some("staffDef" | "scoreDef"));
    let lost = match tag.name {
        "note" | "chord" => {
            if within("graceGrp") && tag.attr("grace").is_none() && !within("chord") {
                losses.note("grace notes, read as normal notes");
            }
            if let Some(slur) = tag.attr("slur") {
                losses.note_n(
                    "slurs",
                    slur.split_whitespace()
                        .filter(|s| s.starts_with('i'))
                        .count(),
                );
            }
            if tag.attr("syl").is_some() {
                losses.note("lyrics");
            }
            if tag.name == "note" {
                *note = Some(NoteAccid {
                    gestural: tag.attr("accid.ges").is_some(),
                    written: tag.attr("accid").is_some_and(|a| a != "n"),
                });
            }
            return;
        }
        // A child `<accid>` is only ever looked through.
        "accid" if parent == Some("note") => {
            if let Some(accid) = note
                && [tag.attr("accid"), tag.attr("accid.ges")]
                    .into_iter()
                    .flatten()
                    .any(|a| a != "n")
            {
                accid.written = true;
            }
            return;
        }
        "dot" if matches!(parent, Some("note" | "chord" | "rest")) => "augmentation dots",
        "scoreDef" => {
            if tag.attr("meter.count").is_some() {
                losses.note("time signatures");
            }
            if tag.attr("key.sig").is_some() {
                losses.note("key signatures");
            }
            if tag.attr("midi.bpm").is_some() {
                losses.note("tempo changes");
            }
            return;
        }
        "clef" if in_def => "clefs",
        "keySig" if in_def => "key signatures",
        "meterSig" if in_def => "time signatures",
        "label" if parent == Some("staffGrp") => "instrument names",
        "label" if parent == Some("staffDef") => {
            if stack.last().is_some_and(|open| open.has_label) {
                return;
            }
            "instrument names"
        }
        "instrDef" if tag.attr("midi.instrnum").is_some() => "MIDI programs",
        "slur" => "slurs",
        "phrase" => "phrase marks",
        "tie" => "ties",
        "syl" => "lyrics",
        "tempo" => "tempo changes",
        "octave" => "ottavas",
        "pedal" => "pedals",
        "reh" => "rehearsal marks",
        "gliss" => "glissandos",
        "arpeg" => "arpeggios",
        "bTrem" | "fTrem" => "tremolos",
        "breath" => "breath marks",
        "caesura" => "caesuras",
        "fing" => "fingerings",
        "fb" => "figured bass",
        "bend" => "bends",
        "harpPedal" => "harp pedal diagrams",
        "tupletSpan" => "tuplets",
        "mRest" => "whole-measure rests",
        "multiRest" => "multi-measure rests",
        "space" => "invisible rests",
        "mRpt" | "mRpt2" | "beatRpt" | "halfmRpt" | "multiRpt" => "measure repeats",
        _ => return,
    };
    losses.note(lost);
}

/// The tag starting `text` (from `<` through `>`, quotes respected) and its
/// length.
fn tag_end(text: &str) -> Option<(&str, usize)> {
    let mut quote = None;
    for (i, c) in text.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => return Some((&text[..=i], i + 1)),
            _ => {}
        }
    }
    None
}

fn local_name(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// A start tag's body (without `<`, `/>` or `>`).
fn parse_tag(body: &str) -> Tag<'_> {
    let name_end = body.find(|c: char| c.is_whitespace()).unwrap_or(body.len());
    let mut attributes = Vec::new();
    let mut rest = &body[name_end..];
    loop {
        rest = rest.trim_start();
        let Some(eq) = rest.find('=') else { break };
        let key = rest[..eq].trim();
        let after = rest[eq + 1..].trim_start();
        let Some(quote) = after.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
            break;
        };
        let Some(end) = after[1..].find(quote) else {
            break;
        };
        attributes.push((key, &after[1..1 + end]));
        rest = &after[end + 2..];
    }
    Tag {
        name: local_name(&body[..name_end]),
        attributes,
    }
}
