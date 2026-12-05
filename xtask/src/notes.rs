//! `check-notes`: the internal design notes stay consistent — every roadmap item either names the
//! specs that build it (each existing under `specs/`, no number claimed by two slugs) or says it is
//! not specified yet; every `D`/`R` reference resolves, and the stated counts match. Skipped when
//! `concepts/` is absent (it is gitignored, so CI never has it).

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
    findings.extend(roadmap_findings(&roadmap, &root.join("specs")));
    findings
}

/// Spec folder names (`NNN-slug`) in `text`.
fn spec_ids(text: &str) -> Vec<String> {
    text.split('`')
        .skip(1)
        .step_by(2)
        .filter(|t| {
            let b = t.as_bytes();
            b.len() > 4
                && b[..3].iter().all(u8::is_ascii_digit)
                && b[3] == b'-'
                && t[4..]
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        })
        .map(str::to_owned)
        .collect()
}

/// Every item either names its specs or says it has none; a named spec exists (when `specs/` is
/// present) and no number belongs to two slugs. Numbers come from `/speckit-specify` in creation
/// order, so a planned item carries none.
fn roadmap_findings(roadmap: &str, specs: &Path) -> Vec<Finding> {
    let mut findings = Vec::new();
    let at = |line: usize, message: String| Finding {
        path: "concepts/ROADMAP.md".into(),
        line,
        message,
    };
    let lines: Vec<&str> = roadmap.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        if !line.starts_with("### `#") {
            continue;
        }
        let body: Vec<&str> = lines[i + 1..]
            .iter()
            .take_while(|l| !l.starts_with('#'))
            .copied()
            .collect();
        let specified = body
            .iter()
            .filter(|l| l.contains("**Specified as:**"))
            .count();
        let unspecified = body
            .iter()
            .filter(|l| l.contains("**Not specified yet**"))
            .count();
        if specified + unspecified != 1 {
            findings.push(at(
                i + 1,
                format!("{line} needs one **Specified as:** or **Not specified yet**"),
            ));
        }
        if unspecified == 1 && body.iter().any(|l| !spec_ids(l).is_empty()) {
            findings.push(at(
                i + 1,
                format!("{line} is not specified yet but names a spec number"),
            ));
        }
    }
    let mut by_number: std::collections::BTreeMap<String, (String, usize)> = Default::default();
    for (i, line) in lines.iter().enumerate() {
        for id in spec_ids(line) {
            if specs.is_dir() && !specs.join(&id).is_dir() {
                findings.push(at(i + 1, format!("`{id}` does not exist under specs/")));
            }
            let number = id[..3].to_owned();
            match by_number.get(&number) {
                Some((other, first)) if *other != id => findings.push(at(
                    i + 1,
                    format!("`{id}` reuses number {number} of `{other}` (line {first})"),
                )),
                Some(_) => {}
                None => {
                    by_number.insert(number, (id, i + 1));
                }
            }
        }
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reused_number_and_a_missing_spec_are_found() {
        let roadmap = "### `#a`\n**Specified as:** `015-venue`\n\n### `#b`\n**Specified as:** `015-balancing-bids`\n\n### `#c`\n**Not specified yet** (slug `c`).\n\n### `#d`\nnothing\n";
        let messages: Vec<_> = roadmap_findings(roadmap, Path::new("/nonexistent"))
            .into_iter()
            .map(|f| f.message)
            .collect();
        assert_eq!(messages.len(), 2, "{messages:?}");
        assert!(messages[0].contains("`#d`"), "{messages:?}");
        assert!(messages[1].contains("reuses number 015"), "{messages:?}");
    }
}
