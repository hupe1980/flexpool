//! `check-publication`: published files never point into the internal notes (`concepts/`) or
//! specifications (`specs/`), which readers of the repository do not have.

use std::path::{Path, PathBuf};

use crate::{Finding, files, is_rust, relative};

const INTERNAL: &[&str] = &["concepts/", "specs/"];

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

/// Every reference to an internal path in a published file (Rust: doc comments only).
#[must_use]
pub fn check(root: &Path) -> Vec<Finding> {
    let mut findings = Vec::new();
    for (file, docs_only) in published(root) {
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        for (i, line) in text.lines().enumerate() {
            let t = line.trim_start();
            if docs_only && !(t.starts_with("///") || t.starts_with("//!")) {
                continue;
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
