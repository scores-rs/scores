//! What a conversion couldn't carry over.
//!
//! Readers note what a file holds that the shared model has no place for
//! (or that the reader doesn't read yet); writers note what the model holds
//! that the format can't express. Approximations count too, named for what
//! was done (`"church modes, read as major"`), so a user can see what to
//! check after converting.

use std::collections::BTreeMap;
use std::fmt;

/// Features a conversion dropped or approximated, each with how often.
///
/// Names are short lowercase plural phrases naming the feature from the
/// user's side (`"lyrics"`, `"tuplets"`, `"slurs into a rest"`), not code
/// identifiers, so they can be shown as they are.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LossReport {
    counts: BTreeMap<String, u32>,
}

impl LossReport {
    pub fn new() -> Self {
        Self::default()
    }

    /// One occurrence of `feature`.
    pub fn note(&mut self, feature: impl Into<String>) {
        self.note_n(feature, 1);
    }

    /// `count` occurrences of `feature`; nothing for none.
    pub fn note_n(&mut self, feature: impl Into<String>, count: usize) {
        if count == 0 {
            return;
        }
        let count = u32::try_from(count).unwrap_or(u32::MAX);
        let entry = self.counts.entry(feature.into()).or_default();
        *entry = entry.saturating_add(count);
    }

    /// Adds everything `other` recorded.
    pub fn merge(&mut self, other: &LossReport) {
        for (feature, count) in other.iter() {
            self.note_n(feature, count as usize);
        }
    }

    /// The recorded features with their counts, sorted by name.
    pub fn iter(&self) -> impl Iterator<Item = (&str, u32)> {
        self.counts
            .iter()
            .map(|(name, count)| (name.as_str(), *count))
    }

    /// How often `feature` was recorded.
    pub fn get(&self, feature: &str) -> u32 {
        self.counts.get(feature).copied().unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.counts.is_empty()
    }
}

/// One feature per line: `lyrics (12)`, the count left out when it's 1.
impl fmt::Display for LossReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, (feature, count)) in self.iter().enumerate() {
            if i > 0 {
                writeln!(f)?;
            }
            if count == 1 {
                write!(f, "{feature}")?;
            } else {
                write!(f, "{feature} ({count})")?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_and_merges() {
        let mut report = LossReport::new();
        report.note("lyrics");
        report.note_n("lyrics", 2);
        report.note_n("tuplets", 0);
        let mut other = LossReport::new();
        other.note("beams");
        report.merge(&other);
        assert_eq!(report.get("lyrics"), 3);
        assert_eq!(report.get("tuplets"), 0);
        assert_eq!(report.to_string(), "beams\nlyrics (3)");
    }
}
