//! flexpool repository guards.
//!
//! Each guard takes the repository root and returns every finding; `cargo xtask <guard>` prints
//! them and fails. Guards are functions so their planted-fixture tests need no subprocess.

#![forbid(unsafe_code)]

use std::fmt;
use std::path::{Path, PathBuf};

pub mod citations;
pub mod conversions;
pub mod docs;
pub mod layering;
pub mod notes;
pub mod pins;
pub mod publication;
pub mod purity;

/// One violation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// File, relative to the root.
    pub path: PathBuf,
    /// 1-based line, or 0 for a whole-file finding.
    pub line: usize,
    /// What is wrong.
    pub message: String,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line == 0 {
            write!(f, "{}: {}", self.path.display(), self.message)
        } else {
            write!(f, "{}:{}: {}", self.path.display(), self.line, self.message)
        }
    }
}

/// Every file under `dir` (recursively) whose name satisfies `keep`, sorted.
#[must_use]
pub fn files(dir: &Path, keep: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if !matches!(name, "target" | "node_modules" | ".git" | "public") {
                    stack.push(path);
                }
            } else if keep(&path) {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

/// True for `.rs` files.
#[must_use]
pub fn is_rust(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "rs")
}

/// The path relative to `root`.
#[must_use]
pub fn relative(root: &Path, path: &Path) -> PathBuf {
    path.strip_prefix(root).unwrap_or(path).to_path_buf()
}

/// Whether a trimmed Rust line is a plain (non-doc) comment.
#[must_use]
pub fn is_plain_comment(trimmed: &str) -> bool {
    trimmed.starts_with("//") && !trimmed.starts_with("///") && !trimmed.starts_with("//!")
}

/// A guard: the repository root in, every finding out.
pub type Guard = fn(&Path) -> Vec<Finding>;

/// Every guard, in the order `check-all` runs them.
pub const GUARDS: &[(&str, Guard)] = &[
    ("check-purity", purity::check),
    ("check-publication", publication::check),
    ("check-conversions", conversions::check),
    ("check-pins", pins::check),
    ("check-notes", notes::check),
    ("check-docs", docs::check),
    ("check-citations", citations::check),
    ("check-layering", layering::check),
];
