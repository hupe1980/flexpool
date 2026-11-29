//! `check-layering`: the command line never links the daemon or its HTTP shell.
//!
//! `flexpool` is an offline tool over the domain crates and `flexpool-files`; `flexpoold` is
//! the daemon. If the CLI depended on `flexpoold` or `flexpool-service`, every server
//! dependency (axum, hyper, the TLS stack) would ship in the CLI and the two binaries could no
//! longer be released or audited apart.

use std::path::Path;

use crate::{Finding, relative};

/// Crates the command line must not depend on, in any dependency table.
pub const FORBIDDEN_FOR_CLI: &[&str] = &["flexpoold", "flexpool-service"];

/// The dependency names declared in a `Cargo.toml`'s `[dependencies]`, `[dev-dependencies]` and
/// `[build-dependencies]` tables, with their 1-based lines.
fn dependencies(text: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut in_deps = false;
    for (i, line) in text.lines().enumerate() {
        let t = line.trim();
        if t.starts_with('[') {
            in_deps = matches!(
                t,
                "[dependencies]" | "[dev-dependencies]" | "[build-dependencies]"
            ) || t.starts_with("[target.") && t.ends_with("dependencies]");
            continue;
        }
        if in_deps
            && !t.starts_with('#')
            && let Some((name, _)) = t.split_once('=')
        {
            found.push((i + 1, name.trim().trim_matches('"').to_owned()));
        }
    }
    found
}

/// Every forbidden dependency of `crates/flexpool`.
#[must_use]
pub fn check(root: &Path) -> Vec<Finding> {
    let manifest = root.join("crates/flexpool/Cargo.toml");
    let Ok(text) = std::fs::read_to_string(&manifest) else {
        return Vec::new();
    };
    dependencies(&text)
        .into_iter()
        .filter(|(_, name)| FORBIDDEN_FOR_CLI.contains(&name.as_str()))
        .map(|(line, name)| Finding {
            path: relative(root, &manifest),
            line,
            message: format!(
                "the CLI depends on `{name}`; it reads files through flexpool-files and never links the daemon"
            ),
        })
        .collect()
}
