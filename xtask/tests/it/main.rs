//! Every guard catches its planted violation and passes a clean tree.

#![allow(clippy::unwrap_used, reason = "tests fail loudly")]

use std::path::Path;

fn tree(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in files {
        let p = dir.path().join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    dir
}

#[test]
fn purity_catches_clock_io_and_spawn_but_not_comments() {
    let t = tree(&[(
        "crates/flexpool-core/src/lib.rs",
        "// SystemTime::now in a comment is fine\n/// docs may say std::fs\nfn a() { let _ = std::time::SystemTime::now(); }\nfn b() { std::fs::read(\"x\"); }\nfn c() { tokio::spawn(async {}); }\n",
    )]);
    let f = xtask::purity::check(t.path());
    assert_eq!(
        f.iter().map(|f| f.line).collect::<Vec<_>>(),
        vec![3, 4, 5],
        "{f:?}"
    );
}

#[test]
fn publication_catches_internal_links_in_docs_but_not_code() {
    let t = tree(&[
        ("README.md", "See [notes](concepts/ARCHITECTURE.md).\n"),
        ("site/content/_index.md", "fine\nsee specs/001-workspace\n"),
        (
            "crates/a/src/lib.rs",
            "//! see concepts/X.md\nconst P: &str = \"specs/\";\n",
        ),
    ]);
    let f = xtask::publication::check(t.path());
    assert_eq!(f.len(), 3, "{f:?}");
}

#[test]
fn conversions_allow_only_the_quantize_boundary() {
    let t = tree(&[
        (
            "crates/flexpool-core/src/quantize.rs",
            "let d = Decimal::from_scientific(&s);\n",
        ),
        (
            "crates/other/src/lib.rs",
            "let a = Decimal::from_f64_retain(x);\nlet b = Decimal::try_from(1.5_f64);\nlet c = Decimal::try_from(7_i64);\n",
        ),
    ]);
    let f = xtask::conversions::check(t.path());
    assert_eq!(
        f.iter().map(|f| f.line).collect::<Vec<_>>(),
        vec![1, 2],
        "{f:?}"
    );
}

/// workspace/SR-005: unpinned actions and images are caught.
#[test]
fn pins_require_shas_and_digests() {
    let t = tree(&[
        (
            ".github/workflows/ci.yml",
            "steps:\n  - uses: actions/checkout@v4\n  - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262 # v4\n",
        ),
        (
            "Dockerfile",
            "FROM rust:1.100 AS build\nFROM build\nFROM gcr.io/distroless/cc@sha256:abc\n",
        ),
    ]);
    let f = xtask::pins::check(t.path());
    assert_eq!(f.len(), 2, "{f:?}");
    assert!(
        f.iter()
            .any(|f| f.path == Path::new(".github/workflows/ci.yml") && f.line == 2)
    );
    assert!(
        f.iter()
            .any(|f| f.path == Path::new("Dockerfile") && f.line == 1)
    );
}

#[test]
fn notes_check_counts_references_and_roadmap() {
    let t = tree(&[
        (
            "concepts/DECISIONS.md",
            "Two decisions so far.\n\n**D1 — a.** x\n\n**D2 — b.** see D3\n",
        ),
        (
            "concepts/RISKS.md",
            "One risks are open.\n\n| **R1** | x |\n",
        ),
        (
            "concepts/ROADMAP.md",
            "### `#a`\ntext\n**Specified as:** `001-a`\n\n### `#b`\nnone\n",
        ),
        ("concepts/OTHER.md", "IT-MinAnf D08 is fine; R2 is not.\n"),
    ]);
    let f = xtask::notes::check(t.path());
    let msgs: Vec<_> = f.iter().map(|f| f.message.clone()).collect();
    assert!(
        msgs.iter().any(|m| m.contains("D3 is referenced")),
        "{msgs:?}"
    );
    assert!(
        msgs.iter().any(|m| m.contains("R2 is referenced")),
        "{msgs:?}"
    );
    assert!(
        msgs.iter()
            .any(|m| m.contains("`#b` needs one **Specified as:** or **Not specified yet**")),
        "{msgs:?}"
    );
    assert_eq!(f.len(), 3, "{msgs:?}");
}

#[test]
fn notes_are_skipped_without_concepts() {
    assert!(xtask::notes::check(tempfile::tempdir().unwrap().path()).is_empty());
}

#[test]
fn docs_require_a_page_per_problem_code_in_both_languages() {
    let t = tree(&[("site/content/problems/not-found.md", "x")]);
    let f = xtask::docs::check(t.path());
    assert_eq!(
        f.len(),
        flexpool_service::problem::ErrorCode::ALL.len() * 2 - 1,
        "every code × 2 languages − 1 present"
    );
}

/// market-replay/SR-004: the bundled rule packs cite only registered, complete sources.
#[test]
fn citations_pass_for_the_bundled_packs_and_list_unverified_sources() {
    assert!(xtask::citations::check(Path::new(".")).is_empty());
    assert!(
        xtask::citations::unverified()
            .iter()
            .any(|w| w.contains("acer-02-2026-hmmcp"))
    );
}

#[test]
fn layering_keeps_the_daemon_out_of_the_cli() {
    let clean =
        "[package]\nname = \"flexpool\"\n\n[dependencies]\nflexpool-files = { workspace = true }\n";
    let t = tree(&[("crates/flexpool/Cargo.toml", clean)]);
    assert!(xtask::layering::check(t.path()).is_empty());
    let linked = "[dependencies]\nflexpoold = { workspace = true }\n\n[dev-dependencies]\n# flexpool-service is fine in a comment\nflexpool-service = { workspace = true }\n";
    let t = tree(&[("crates/flexpool/Cargo.toml", linked)]);
    let lines: Vec<usize> = xtask::layering::check(t.path())
        .iter()
        .map(|f| f.line)
        .collect();
    assert_eq!(lines, [2, 6]);
}

/// 033-afrr-loop/SR-004: the real-time core reaches no planner, not even through another crate.
#[test]
fn layering_keeps_the_planner_out_of_the_realtime_core() {
    let core = "[package]\nname = \"flexrtd\"\n\n[dependencies]\nflexpool-rt = { workspace = true }\nflexpool-files = { workspace = true }\n";
    let rt = "[dependencies]\nflexpool-core = { workspace = true }\n";
    let files = "[dependencies]\nflexpool-sim = { workspace = true }\n";
    let t = tree(&[
        ("services/flexrtd/Cargo.toml", core),
        ("crates/flexpool-rt/Cargo.toml", rt),
        ("crates/flexpool-files/Cargo.toml", files),
    ]);
    assert!(xtask::layering::check(t.path()).is_empty());
    let planner = "[dependencies]\nflexpool-sim = { workspace = true }\nflexpool-plan = { workspace = true }\n";
    let t = tree(&[
        ("services/flexrtd/Cargo.toml", core),
        ("crates/flexpool-rt/Cargo.toml", rt),
        ("crates/flexpool-files/Cargo.toml", planner),
    ]);
    let found = xtask::layering::check(t.path());
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].line, 6, "the first hop in flexrtd's manifest");
    assert!(
        found[0].message.contains("flexrtd → flexpool-files"),
        "{}",
        found[0].message
    );
}

#[test]
fn the_real_cli_links_no_daemon() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    assert_eq!(xtask::layering::check(&root), []);
}

#[test]
fn publication_catches_citations_of_internal_documents() {
    let t = tree(&[
        (
            "README.md",
            "Exact decimals (constitution IV).\nThe UFTP spec says so.\n",
        ),
        (
            "crates/x/src/lib.rs",
            "//! Paging (spec 006 US4).\n//! see research R4\n// constitution III in a line comment is fine\n",
        ),
        (
            "site/content/a.md",
            "A constitution for the grid is fine.\n",
        ),
    ]);
    let found: Vec<(String, usize)> = xtask::publication::check(t.path())
        .iter()
        .map(|f| (f.path.display().to_string(), f.line))
        .collect();
    assert_eq!(
        found,
        [
            ("README.md".to_owned(), 1),
            ("crates/x/src/lib.rs".to_owned(), 1),
            ("crates/x/src/lib.rs".to_owned(), 2)
        ]
    );
}

#[test]
fn publication_keeps_the_stack_out_of_published_crates() {
    let t = tree(&[
        (
            "crates/pub/Cargo.toml",
            "[package]\nname = \"pub\"\npublish     = true\n",
        ),
        (
            "crates/pub/src/lib.rs",
            "//! Maps onto urn:open-utility-stack:flex-offer:1.\npub fn a() {}\n",
        ),
        ("crates/pub/README.md", "Part of the Open Utility Stack.\n"),
        (
            "crates/daemonish/Cargo.toml",
            "[package]\nname = \"daemonish\"\npublish.workspace = true\n",
        ),
        (
            "crates/daemonish/src/lib.rs",
            "pub const U: &str = \"urn:open-utility-stack:flex-offer:1\";\n",
        ),
    ]);
    let found: Vec<String> = xtask::publication::check(t.path())
        .into_iter()
        .map(|f| f.path.to_string_lossy().replace('\\', "/"))
        .collect();
    assert_eq!(found, ["crates/pub/README.md", "crates/pub/src/lib.rs"]);
}
