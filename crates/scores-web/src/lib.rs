//! WASM bindings exposing score format conversion to the browser.
//!
//! Compiled with `wasm-pack build --target web`, this produces an ES module
//! (`pkg/scores_web.js` + `.wasm`) that `web/index.html` loads directly -
//! see that file for a minimal file-in/file-out demo UI.

use scores_core::{FormatRegistry, LossReport};
use wasm_bindgen::prelude::*;

fn build_registry() -> FormatRegistry {
    let mut registry = FormatRegistry::new();
    registry.register(Box::new(scores_format_musicxml::MusicXmlFormat));
    registry.register(Box::new(scores_format_mei::MeiFormat));
    registry.register(Box::new(scores_format_midi::MidiFormat));
    registry.register(Box::new(scores_format_abc::AbcFormat));
    registry.register(Box::new(scores_format_rtttl::RtttlFormat));
    registry.register(Box::new(scores_format_chordpro::ChordProFormat));
    registry.register(Box::new(scores_format_guitarpro::GuitarProFormat));
    registry.register(Box::new(scores_format_musescore::MuseScoreFormat));
    registry.register(Box::new(scores_format_primus::PrimusFormat));
    registry.register(Box::new(scores_format_finale::FinaleFormat));
    registry.register(Box::new(scores_format_forte::ForteFormat));
    registry
}

#[wasm_bindgen(start)]
pub fn init() {
    console_error_panic_hook::set_once();
}

/// Converts `data` from one registered format to another, identified by
/// [`scores_core::Format::id`] (see [`list_formats`]).
#[wasm_bindgen]
pub fn convert(data: &[u8], from: &str, to: &str) -> Result<Vec<u8>, JsValue> {
    convert_reporting(data, from, to).map(|conversion| conversion.data)
}

/// A conversion's output and what it lost.
#[wasm_bindgen]
pub struct Conversion {
    data: Vec<u8>,
    warnings: Vec<String>,
}

#[wasm_bindgen]
impl Conversion {
    /// The converted file.
    #[wasm_bindgen(getter)]
    pub fn data(&self) -> Vec<u8> {
        self.data.clone()
    }

    /// What reading and writing lost or approximated, one line each
    /// (`"reading: lyrics (12)"`).
    #[wasm_bindgen(getter)]
    pub fn warnings(&self) -> Vec<String> {
        self.warnings.clone()
    }
}

/// Like [`convert`], also returning what the conversion lost.
#[wasm_bindgen]
pub fn convert_reporting(data: &[u8], from: &str, to: &str) -> Result<Conversion, JsValue> {
    let registry = build_registry();

    let from_format = registry
        .by_id(from)
        .ok_or_else(|| JsValue::from_str(&format!("unknown source format '{from}'")))?;
    let to_format = registry
        .by_id(to)
        .ok_or_else(|| JsValue::from_str(&format!("unknown target format '{to}'")))?;

    let mut read_losses = LossReport::new();
    let score = from_format
        .read_reporting(data, &mut read_losses)
        .map_err(|e| JsValue::from_str(&format!("failed to parse input as {from}: {e}")))?;
    let mut write_losses = LossReport::new();
    let data = to_format
        .write_reporting(&score, &mut write_losses)
        .map_err(|e| JsValue::from_str(&format!("failed to convert to {to}: {e}")))?;

    let warnings = [("reading", &read_losses), ("writing", &write_losses)]
        .into_iter()
        .flat_map(|(step, losses)| {
            losses
                .to_string()
                .lines()
                .map(|line| format!("{step}: {line}"))
                .collect::<Vec<_>>()
        })
        .collect();
    Ok(Conversion { data, warnings })
}

/// Returns the registered formats as a JSON array of
/// `{ id, name, extensions, writable }` objects, for building a format
/// picker (read-only formats have `writable: false`).
#[wasm_bindgen]
pub fn list_formats() -> String {
    let registry = build_registry();
    let entries: Vec<String> = registry
        .iter()
        .map(|format| {
            let extensions = format
                .extensions()
                .iter()
                .map(|e| format!("\"{e}\""))
                .collect::<Vec<_>>()
                .join(",");
            format!(
                r#"{{"id":"{}","name":"{}","extensions":[{}],"writable":{}}}"#,
                format.id(),
                format.name(),
                extensions,
                format.can_write()
            )
        })
        .collect();
    format!("[{}]", entries.join(","))
}
