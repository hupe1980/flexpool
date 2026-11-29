//! `check-conversions`: only `flexpool_core::quantize` turns a float into a `Decimal`: planners
//! may compute in floats, market quantities never are. Clippy bans the named `from_f64_retain`-style methods; this guard catches the
//! trait-method and string routes clippy cannot see.

use std::path::Path;

use crate::{Finding, files, is_plain_comment, is_rust, relative};

/// The one file allowed to convert.
pub const BOUNDARY: &str = "crates/flexpool-core/src/quantize.rs";

const PATTERNS: &[&str] = &[
    "from_f64",
    "from_f32",
    "from_scientific",
    "Decimal::try_from(",
    "Decimal::from_str(&format!",
    "Decimal::from_str(&value.to_string",
];

/// Every float-to-decimal conversion outside the boundary.
#[must_use]
pub fn check(root: &Path) -> Vec<Finding> {
    let mut findings = Vec::new();
    for dir in ["crates", "services"] {
        for file in files(&root.join(dir), &is_rust) {
            let rel = relative(root, &file);
            if rel == Path::new(BOUNDARY) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            for (i, line) in text.lines().enumerate() {
                let t = line.trim_start();
                if is_plain_comment(t) || t.starts_with("///") || t.starts_with("//!") {
                    continue;
                }
                for p in PATTERNS {
                    let float_try_from = *p == "Decimal::try_from("
                        && !(line.contains("f64") || line.contains("f32"));
                    if line.contains(p) && !float_try_from {
                        findings.push(Finding {
                            path: rel.clone(),
                            line: i + 1,
                            message: format!("`{p}` converts a float into a Decimal outside {BOUNDARY}; use flexpool_core::quantize"),
                        });
                    }
                }
            }
        }
    }
    findings
}
