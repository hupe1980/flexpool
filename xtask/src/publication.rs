//! `check-publication`: published files never point into the internal notes (`concepts/`) or
//! specifications (`specs/`), which readers of the repository do not have, nor cite them by
//! the names they go by there ("constitution IV", "research R4", "spec 006", the local
//! `FEEDBACK_*.md` reports). A reader should find the rule itself, not a pointer to it.
//!
//! A crate published to crates.io also knows no stack: its sources and README never name the Open
//! Utility Stack, its profiles or URNs, so it stays usable outside it. Profile names and URNs live
//! only in the daemons.

use std::path::{Path, PathBuf};

use crate::{Finding, files, is_rust, relative};

const INTERNAL: &[&str] = &["concepts/", "specs/", "FEEDBACK_"];

/// Phrases that cite an internal document by name; each is followed by a number.
const CITATIONS: &[&str] = &[
    "constitution ",
    "Constitution ",
    "research R",
    "(spec 0",
    "(spec 1",
];

/// Whether `line` cites an internal document: a citation phrase directly followed by a
/// roman numeral or a digit.
fn cites(line: &str) -> Option<&'static str> {
    CITATIONS.iter().copied().find(|c| {
        line.match_indices(c).any(|(i, m)| {
            line[i + m.len()..].chars().next().is_some_and(|ch| {
                ch.is_ascii_digit() || "IVX".contains(ch) || m.ends_with('0') || m.ends_with('1')
            })
        })
    })
}

fn published(root: &Path) -> Vec<(PathBuf, bool)> {
    let mut out: Vec<(PathBuf, bool)> = [
        "README.md",
        "CHANGELOG.md",
        "CONTRIBUTING.md",
        "SECURITY.md",
        "THREAT_MODEL.md",
    ]
    .iter()
    .map(|n| (root.join(n), false))
    .filter(|(p, _)| p.exists())
    .collect();
    let md = |p: &Path| p.extension().is_some_and(|e| e == "md");
    out.extend(
        files(&root.join("site").join("content"), &md)
            .into_iter()
            .map(|p| (p, false)),
    );
    for dir in ["crates", "services"] {
        out.extend(
            files(&root.join(dir), &|p: &Path| {
                md(p)
                    && p.file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with("README"))
            })
            .into_iter()
            .map(|p| (p, false)),
        );
        out.extend(
            files(&root.join(dir), &is_rust)
                .into_iter()
                .map(|p| (p, true)),
        );
    }
    out
}

/// What names the stack.
const STACK: &[&str] = &[
    "open-utility-stack",
    "Open Utility Stack",
    "urn:open-utility-stack",
];

/// The directories of the crates that go to crates.io (`publish = true` in their manifest).
fn published_crates(root: &Path) -> Vec<PathBuf> {
    let Ok(dirs) = std::fs::read_dir(root.join("crates")) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = dirs
        .filter_map(Result::ok)
        .map(|d| d.path())
        .filter(|d| {
            std::fs::read_to_string(d.join("Cargo.toml"))
                .is_ok_and(|m| m.lines().any(|l| l.replace(' ', "") == "publish=true"))
        })
        .collect();
    out.sort();
    out
}

/// Every place a published crate names the stack.
fn stack_names(root: &Path) -> Vec<Finding> {
    let mut findings = Vec::new();
    for dir in published_crates(root) {
        let mut paths = files(&dir, &|p: &Path| {
            is_rust(p) || p.extension().is_some_and(|e| e == "md")
        });
        paths.sort();
        for file in paths {
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            for (i, line) in text.lines().enumerate() {
                if let Some(name) = STACK.iter().find(|n| line.contains(*n)) {
                    findings.push(Finding {
                        path: relative(root, &file),
                        line: i + 1,
                        message: format!(
                            "a published crate names the stack (`{name}`); profiles and URNs live in the daemons"
                        ),
                    });
                }
            }
        }
    }
    findings
}

/// Every reference to an internal path in a published file (Rust: doc comments only), and every
/// place a published crate names the stack.
#[must_use]
pub fn check(root: &Path) -> Vec<Finding> {
    let mut findings = stack_names(root);
    for (file, docs_only) in published(root) {
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        for (i, line) in text.lines().enumerate() {
            let t = line.trim_start();
            if docs_only && !(t.starts_with("///") || t.starts_with("//!")) {
                continue;
            }
            if let Some(c) = cites(line) {
                findings.push(Finding {
                    path: relative(root, &file),
                    line: i + 1,
                    message: format!(
                        "published text cites an internal document (`{}…`); state the rule instead",
                        c.trim_end()
                    ),
                });
            }
            for internal in INTERNAL {
                if line.contains(internal) {
                    findings.push(Finding {
                        path: relative(root, &file),
                        line: i + 1,
                        message: format!(
                            "published text references `{internal}`, which is internal"
                        ),
                    });
                }
            }
        }
    }
    findings
}
