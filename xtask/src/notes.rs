//! `check-notes`: the internal design notes stay consistent — every roadmap item names one spec,
//! every `D`/`R` reference resolves, and the stated counts match. Skipped when `concepts/` is
//! absent (it is gitignored, so CI never has it).

use std::collections::BTreeSet;
use std::path::Path;

use crate::{Finding, files};

const NUMBERS: &[&str] = &[
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
    "twenty",
];

fn word_number(word: &str) -> Option<usize> {
    let w = word.to_ascii_lowercase();
    if let Some(i) = NUMBERS.iter().position(|n| *n == w) {
        return Some(i);
    }
    for (prefix, tens) in [("twenty", 20), ("thirty", 30), ("forty", 40)] {
        if w == prefix {
            return Some(tens);
        }
        if let Some(unit) = w.strip_prefix(prefix).and_then(|r| r.strip_prefix('-')) {
            return NUMBERS.iter().position(|n| *n == unit).map(|u| tens + u);
        }
    }
    None
}

fn ids(text: &str, prefix: char) -> BTreeSet<usize> {
    let bytes = text.as_bytes();
    let mut out = BTreeSet::new();
    for (i, c) in text.char_indices() {
        if c != prefix || (i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'-'))
        {
            continue;
        }
        let digits: String = text[i + 1..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        let after = text[i + 1 + digits.len()..].chars().next();
        if !digits.is_empty()
            && digits.len() <= 2
            && !digits.starts_with('0')
            && !after.is_some_and(|a| a.is_ascii_alphanumeric())
            && let Ok(n) = digits.parse()
        {
            out.insert(n);
        }
    }
    out
}

/// Every inconsistency in `concepts/`.
#[must_use]
pub fn check(root: &Path) -> Vec<Finding> {
    let dir = root.join("concepts");
    if !dir.exists() {
        return Vec::new();
    }
    let mut findings = Vec::new();
    let read = |n: &str| std::fs::read_to_string(dir.join(n)).unwrap_or_default();
    let decisions = read("DECISIONS.md");
    let risks = read("RISKS.md");
    let defined_d: BTreeSet<usize> = decisions
        .lines()
        .filter_map(|l| l.strip_prefix("**D"))
        .filter_map(|r| r.split(' ').next()?.parse().ok())
        .collect();
    let defined_r: BTreeSet<usize> = risks
        .lines()
        .filter_map(|l| l.strip_prefix("| **R"))
        .filter_map(|r| r.split('*').next()?.parse().ok())
        .collect();

    for (file, count_word, defined) in [
        ("DECISIONS.md", "decisions", &defined_d),
        ("RISKS.md", "risks", &defined_r),
    ] {
        let text = read(file);
        if let Some(line) = text.lines().find(|l| l.contains(&format!(" {count_word}")))
            && let Some(n) = line.split_whitespace().next().and_then(word_number)
            && n != defined.len()
        {
            findings.push(Finding {
                path: format!("concepts/{file}").into(),
                line: 0,
                message: format!("states {n} {count_word} but defines {}", defined.len()),
            });
        }
    }

    let md = |p: &Path| p.extension().is_some_and(|e| e == "md");
    for file in files(&dir, &md) {
        if file.components().any(|c| c.as_os_str() == "research") {
            continue;
        }
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        // TSO section ids (`IT-MinAnf D08`) are not decisions.
        let cleaned = text
            .replace("IT-MinAnf D", "IT-MinAnf x")
            .replace("D01/D05", "x");
        for (prefix, defined) in [('D', &defined_d), ('R', &defined_r)] {
            for id in ids(&cleaned, prefix) {
                if !defined.contains(&id) {
                    findings.push(Finding {
                        path: crate::relative(root, &file),
                        line: 0,
                        message: format!("{prefix}{id} is referenced but not defined"),
                    });
                }
            }
        }
    }

    let roadmap = read("ROADMAP.md");
    let lines: Vec<&str> = roadmap.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        if line.starts_with("### `#") {
            let specified = lines[i + 1..]
                .iter()
                .take_while(|l| !l.starts_with('#'))
                .filter(|l| l.contains("**Specified as:**"))
                .count();
            if specified != 1 {
                findings.push(Finding {
                    path: "concepts/ROADMAP.md".into(),
                    line: i + 1,
                    message: format!("{line} names {specified} specs, expected exactly one"),
                });
            }
        }
    }
    findings
}
