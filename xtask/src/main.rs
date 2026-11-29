//! `cargo xtask <guard>` — see `cargo xtask help`.

use std::path::PathBuf;
use std::process::ExitCode;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn run(name: &str, guard: fn(&std::path::Path) -> Vec<xtask::Finding>) -> bool {
    let findings = guard(&root());
    if name == "check-citations" {
        for w in xtask::citations::unverified() {
            println!("  {w}");
        }
    }
    if findings.is_empty() {
        println!("✓ {name}");
        true
    } else {
        eprintln!("✗ {name}: {} finding(s)", findings.len());
        for f in findings {
            eprintln!("  {f}");
        }
        false
    }
}

fn main() -> ExitCode {
    let arg = std::env::args().nth(1).unwrap_or_else(|| "help".to_owned());
    let ok = match arg.as_str() {
        "check-all" => xtask::GUARDS
            .iter()
            .map(|(n, g)| run(n, *g))
            .fold(true, |a, b| a & b),
        name => match xtask::GUARDS.iter().find(|(n, _)| *n == name) {
            Some((n, g)) => run(n, *g),
            None => {
                println!(
                    "usage: cargo xtask <check-all|{}>",
                    xtask::GUARDS
                        .iter()
                        .map(|(n, _)| *n)
                        .collect::<Vec<_>>()
                        .join("|")
                );
                return if name == "help" {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::from(2)
                };
            }
        },
    };
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
