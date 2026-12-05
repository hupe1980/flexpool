//! `check-layering`: the command line never links the daemon or its HTTP shell, and the
//! real-time core never reaches the planning plane.
//!
//! `flexpool` is an offline tool over the domain crates and `flexpool-files`; `flexpoold` is
//! the daemon. If the CLI depended on `flexpoold` or `flexpool-service`, every server
//! dependency (axum, hyper, the TLS stack) would ship in the CLI and the two binaries could no
//! longer be released or audited apart.

use std::path::{Path, PathBuf};

use crate::{Finding, relative};

/// Crates the command line must not depend on, in any dependency table.
pub const FORBIDDEN_FOR_CLI: &[&str] = &["flexpoold", "flexpool-service"];

/// The real-time core and its crate, and what they must not reach, directly or through another
/// workspace crate: the core runs from the plan it holds, never from the planner (constitution II).
pub const REALTIME: &[&str] = &["flexrtd", "flexpool-rt"];
/// Crates the real-time core must not reach.
pub const FORBIDDEN_FOR_REALTIME: &[&str] = &["flexpoold", "flexpool-plan", "flexpool-forecast"];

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

/// Every layering finding: the command line's and the real-time core's.
#[must_use]
pub fn check(root: &Path) -> Vec<Finding> {
    let mut findings = check_cli(root);
    findings.extend(check_realtime(root));
    findings
}

/// Every forbidden dependency of `crates/flexpool`.
#[must_use]
pub fn check_cli(root: &Path) -> Vec<Finding> {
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

/// A workspace crate's manifest, if `name` is one.
fn manifest_of(root: &Path, name: &str) -> Option<PathBuf> {
    ["crates", "services"]
        .iter()
        .map(|d| root.join(d).join(name).join("Cargo.toml"))
        .find(|p| p.is_file())
}

/// Every forbidden crate the real-time core reaches, with the path it takes.
#[must_use]
pub fn check_realtime(root: &Path) -> Vec<Finding> {
    let mut findings = Vec::new();
    for start in REALTIME {
        let Some(manifest) = manifest_of(root, start) else {
            continue;
        };
        // Depth first through workspace crates; each crate visited once.
        // (crate, the crates walked to it, the line of the first hop in the start manifest)
        let mut stack: Vec<(String, Vec<String>, usize)> =
            vec![((*start).to_owned(), Vec::new(), 1)];
        let mut seen: Vec<String> = Vec::new();
        while let Some((name, path, first)) = stack.pop() {
            if seen.contains(&name) {
                continue;
            }
            seen.push(name.clone());
            let Some(m) = manifest_of(root, &name) else {
                continue;
            };
            let Ok(text) = std::fs::read_to_string(&m) else {
                continue;
            };
            for (line, dep) in dependencies(&text) {
                let mut via = path.clone();
                via.push(name.clone());
                let first = if path.is_empty() { line } else { first };
                if FORBIDDEN_FOR_REALTIME.contains(&dep.as_str()) {
                    findings.push(Finding {
                        path: relative(root, &manifest),
                        line: first,
                        message: format!(
                            "`{start}` reaches `{dep}` via {}: the real-time core runs from its held plan, never from the planner",
                            via.join(" → ")
                        ),
                    });
                } else if manifest_of(root, &dep).is_some() {
                    stack.push((dep, via, first));
                }
            }
        }
    }
    findings
}
