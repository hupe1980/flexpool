//! `check-purity`: domain crates read no clock, perform no I/O and spawn no task.

use std::path::Path;

use crate::{Finding, files, is_plain_comment, is_rust, relative};

/// Crates that must stay pure.
pub const PURE: &[&str] = &[
    "flexpool-core",
    "flexpool-portfolio",
    "flexpool-rules",
    "flexpool-sim",
    "flexpool-telemetry",
    "flexpool-alarms",
    "flexpool-forecast",
    "flexpool-plan",
    "flexpool-pq",
    "flexpool-rt",
];

const FORBIDDEN: &[(&str, &str)] = &[
    ("SystemTime::now", "reads the clock"),
    ("Instant::now", "reads the clock"),
    ("OffsetDateTime::now", "reads the clock"),
    ("std::fs", "performs file I/O"),
    ("std::env", "reads the environment"),
    ("std::net", "performs network I/O"),
    ("std::process", "spawns or exits processes"),
    ("std::thread", "spawns threads"),
    ("thread::spawn", "spawns threads"),
    ("tokio::", "depends on the async runtime"),
    ("unsafe {", "uses unsafe"),
    ("unsafe fn", "uses unsafe"),
    ("unsafe impl", "uses unsafe"),
];

/// Every forbidden reference in the pure crates' sources.
#[must_use]
pub fn check(root: &Path) -> Vec<Finding> {
    let mut findings = Vec::new();
    for krate in PURE {
        for file in files(&root.join("crates").join(krate).join("src"), &is_rust) {
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            for (i, line) in text.lines().enumerate() {
                let trimmed = line.trim_start();
                if is_plain_comment(trimmed)
                    || trimmed.starts_with("///")
                    || trimmed.starts_with("//!")
                {
                    continue;
                }
                for (pattern, why) in FORBIDDEN {
                    if line.contains(pattern) {
                        findings.push(Finding {
                            path: relative(root, &file),
                            line: i + 1,
                            message: format!("`{pattern}` {why}; {krate} is a pure domain crate"),
                        });
                    }
                }
            }
        }
    }
    findings
}
