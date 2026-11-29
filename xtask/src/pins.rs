//! `check-pins` (workspace/SR-005): every CI action is pinned to a commit hash, every base image to a digest.

use std::path::Path;

use crate::{Finding, files, relative};

fn is_sha(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Every unpinned `uses:` and `FROM`.
#[must_use]
pub fn check(root: &Path) -> Vec<Finding> {
    let mut findings = Vec::new();
    let yml = |p: &Path| p.extension().is_some_and(|e| e == "yml" || e == "yaml");
    for file in files(&root.join(".github"), &yml) {
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        for (i, line) in text.lines().enumerate() {
            let t = line.trim_start().trim_start_matches("- ");
            if let Some(spec) = t.strip_prefix("uses:") {
                let spec = spec.split('#').next().unwrap_or("").trim();
                if spec.starts_with("./") {
                    continue;
                }
                if !spec.rsplit_once('@').is_some_and(|(_, r)| is_sha(r)) {
                    findings.push(Finding {
                        path: relative(root, &file),
                        line: i + 1,
                        message: format!(
                            "action `{spec}` is not pinned to a 40-character commit hash"
                        ),
                    });
                }
            }
        }
    }
    let docker = |p: &Path| {
        p.file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("Dockerfile"))
    };
    for file in files(root, &docker) {
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let mut stages: Vec<String> = Vec::new();
        for (i, line) in text.lines().enumerate() {
            let t = line.trim();
            let Some(rest) = t.strip_prefix("FROM ").or_else(|| t.strip_prefix("from ")) else {
                continue;
            };
            let words: Vec<&str> = rest
                .split_whitespace()
                .filter(|w| !w.starts_with("--"))
                .collect();
            let image = words.first().copied().unwrap_or("");
            if let Some(pos) = words.iter().position(|w| w.eq_ignore_ascii_case("as"))
                && let Some(name) = words.get(pos + 1)
            {
                stages.push((*name).to_owned());
            }
            if image == "scratch" || stages.iter().any(|s| s == image) {
                continue;
            }
            if !image.contains("@sha256:") {
                findings.push(Finding {
                    path: relative(root, &file),
                    line: i + 1,
                    message: format!("base image `{image}` is not pinned by @sha256 digest"),
                });
            }
        }
    }
    findings
}
