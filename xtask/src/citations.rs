//! `check-citations` (market-replay/SR-004): every rule entry cites a registered, complete source; overlapping
//! validity is refused. Unverified sources are listed as warnings, never hidden.

use std::path::Path;

use flexpool_rules::{RuleBook, SourceStatus};

use crate::Finding;

/// Every problem in the bundled rule packs.
#[must_use]
pub fn check(_root: &Path) -> Vec<Finding> {
    match RuleBook::bundled() {
        Ok(_) => Vec::new(),
        Err(problems) => problems
            .into_iter()
            .map(|p| Finding {
                path: "rules".into(),
                line: 0,
                message: p.to_string(),
            })
            .collect(),
    }
}

/// Sources not yet confirmed against their primary document, with the rules that cite them.
#[must_use]
pub fn unverified() -> Vec<String> {
    let Ok(book) = RuleBook::bundled() else {
        return Vec::new();
    };
    book.sources()
        .filter(|s| s.status == SourceStatus::Unverified)
        .map(|s| {
            let rules: Vec<_> = book
                .entries()
                .filter(|e| e.source == s.id)
                .map(|e| e.id.as_str())
                .collect();
            format!(
                "⚠ unverified source {} ({}) cited by {}",
                s.id,
                s.url,
                rules.join(", ")
            )
        })
        .collect()
}
