// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! `sqleq-frontend` reads a pair file's `-- dialect:` header (issue #509).
//!
//! The header was read by `sqleq-check` alone, which turned it into `--dialect`. Run by hand on a
//! file headed `-- dialect: sqlite`, the frontend lowered the pair as PostgreSQL and wrote a plan
//! with no `dialect` in it, which a prover then proved: a proof about a pair nobody wrote. The
//! file's own word now decides, read by the one reader `sqleq-check` reads it with
//! ([`sqleq::check::inputs::single_file`]): the header, then `--dialect`, then PostgreSQL; the two
//! against each other are a usage error, and so is a header that names a dialect there is no
//! reading of without a `--dialect` to read it as.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_sqleq-frontend");

/// The pair of #509. A `TEXT PRIMARY KEY` of SQLite holds `NULL`, so the first query leaves rows
/// out there; in PostgreSQL the key is `NOT NULL` and the two are one query.
const BADGE: &str = "CREATE TABLE badge (code TEXT PRIMARY KEY, owner INTEGER);\n\
                     SELECT owner FROM badge WHERE code IS NOT NULL;\n\
                     SELECT owner FROM badge;\n";

/// A pair every dialect here reads.
const STAFF: &str = "CREATE TABLE staff (id INTEGER PRIMARY KEY, name VARCHAR(20));\n\
                     SELECT name FROM staff WHERE id = 1;\n\
                     SELECT name FROM staff WHERE 1 = id;\n";

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("dialect-header-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    path
}

fn headed(dialect: &str, pair: &str) -> String {
    format!("-- a pair\n-- dialect: {dialect}\n{pair}")
}

/// The frontend on `input`, with `flags`, writing to `out`.
fn run(flags: &[&str], input: &Path, out: &Path) -> Output {
    let _ = std::fs::remove_file(out);
    Command::new(BIN).args(flags).arg(input).arg(out).output().unwrap()
}

/// The plan a run that must succeed wrote, as text and as JSON.
#[track_caller]
fn plan(flags: &[&str], input: &Path, out: &Path) -> (String, serde_json::Value) {
    let got = run(flags, input, out);
    assert!(got.status.success(), "{flags:?} {}: {got:?}", input.display());
    let text = std::fs::read_to_string(out).unwrap();
    let json = serde_json::from_str(&text).unwrap();
    (text, json)
}

/// A run that must be a usage error: exit 2, no plan, and what it said.
#[track_caller]
fn refused(flags: &[&str], input: &Path, out: &Path) -> String {
    let got = run(flags, input, out);
    assert_eq!(got.status.code(), Some(2), "{flags:?} {}: {got:?}", input.display());
    assert!(!out.exists(), "a plan was written beside a usage error");
    String::from_utf8_lossy(&got.stderr).into_owned()
}

fn dialect_of(plan: &serde_json::Value) -> Option<&str> {
    plan.get("dialect").and_then(serde_json::Value::as_str)
}

/// The header is enough: the plan names the dialect, and is the plan `--dialect` gives for the
/// same text. Before #509 it was PostgreSQL's plan, with no `dialect`.
#[test]
fn a_header_alone_names_the_dialect_the_pair_is_lowered_in() {
    let dir = scratch("alone");
    let out = dir.join("out.json");
    for (dialect, pair) in [("sqlite", BADGE), ("mysql", STAFF), ("sqlite", STAFF)] {
        let file = write(&dir, "headed.sql", &headed(dialect, pair));
        let (by_header, json) = plan(&[], &file, &out);
        assert_eq!(dialect_of(&json), Some(dialect), "{by_header}");
        // The option that agrees changes nothing.
        let (with_both, _) = plan(&["--dialect", dialect], &file, &out);
        assert_eq!(by_header, with_both, "{dialect}");
        // And the header says what the option says of a file that has none.
        let bare = write(&dir, "bare.sql", pair);
        let (by_option, _) = plan(&["--dialect", dialect], &bare, &out);
        assert_eq!(by_header, by_option, "{dialect}");
    }
}

/// The pair of #509 is two plans: SQLite's, where the queries differ, and PostgreSQL's, where the
/// key cannot be `NULL`. Which one is written is the file's word, not the command line's silence.
#[test]
fn the_plan_of_a_sqlite_pair_is_not_the_plan_postgres_would_have_of_it() {
    let dir = scratch("badge");
    let out = dir.join("out.json");
    let (lite, json) = plan(&[], &write(&dir, "lite.sql", &headed("sqlite", BADGE)), &out);
    assert_eq!(dialect_of(&json), Some("sqlite"));
    let (pg, json) = plan(&[], &write(&dir, "pg.sql", BADGE), &out);
    assert_eq!(dialect_of(&json), None, "a PostgreSQL plan names no dialect");
    assert_ne!(lite, pg);
    // A header that names PostgreSQL is the same as none.
    let (named, _) = plan(&[], &write(&dir, "named.sql", &headed("postgres", BADGE)), &out);
    assert_eq!(named, pg);
    let (both, _) = plan(&["--dialect", "postgres"], &write(&dir, "named.sql", &headed("postgres", BADGE)), &out);
    assert_eq!(both, pg);
}

/// `--dialect` against the header is refused, and the refusal names both: one of the two is
/// wrong, and the frontend does not pick.
#[test]
fn the_option_against_the_header_is_a_usage_error_that_names_both() {
    let dir = scratch("against");
    let out = dir.join("out.json");
    for (header, option) in [("sqlite", "mysql"), ("sqlite", "postgres"), ("mysql", "sqlite"), ("postgres", "mysql")] {
        let file = write(&dir, "pair.sql", &headed(header, STAFF));
        let said = refused(&["--dialect", option], &file, &out);
        assert!(said.contains(&format!("`dialect: {header}`")), "{said}");
        assert!(said.contains(&format!("`--dialect {option}`")), "{said}");
        assert!(said.contains("pair.sql"), "{said}");
    }
}

/// A header that names a dialect there is no reading of is read as `--dialect` says, which is
/// what `sqleq-check --other-dialects-as` asks for, and is not read as PostgreSQL unasked.
#[test]
fn a_dialect_there_is_no_reading_of_is_read_as_the_option_says_or_not_at_all() {
    let dir = scratch("other");
    let out = dir.join("out.json");
    for other in sqleq::check::inputs::OTHER_DIALECTS {
        let file = write(&dir, "pair.sql", &headed(other, STAFF));
        let said = refused(&[], &file, &out);
        assert!(said.contains(&format!("`dialect: {other}` is a dialect there is no reading of")), "{said}");
        assert!(said.contains("`--dialect`"), "{said}");
        let (_, json) = plan(&["--dialect", "postgres"], &file, &out);
        assert_eq!(dialect_of(&json), None);
        let (_, json) = plan(&["--dialect", "sqlite"], &file, &out);
        assert_eq!(dialect_of(&json), Some("sqlite"));
    }
}

/// A line that was meant as the header and is not one, or a header that names nothing, is an
/// error: read as a comment it would leave the pair to be lowered as PostgreSQL.
#[test]
fn a_header_that_is_not_read_is_an_error_and_not_a_comment() {
    let dir = scratch("misspelled");
    let out = dir.join("out.json");
    for text in [
        format!("-- Dialect: mysql\n{STAFF}"),
        format!("--dialect: mysql\n{STAFF}"),
        format!("/* dialect: mysql */\n{STAFF}"),
        format!("{STAFF}-- dialect: mysql\n"),
    ] {
        let file = write(&dir, "pair.sql", &text);
        for flags in [&[][..], &["--dialect", "mysql"][..]] {
            let said = refused(flags, &file, &out);
            assert!(said.contains("names a dialect and is not the header that is read"), "{text:?}: {said}");
        }
    }
    let said = refused(&[], &write(&dir, "pair.sql", &headed("mysqll", STAFF)), &out);
    assert!(said.contains("`dialect: mysqll` is not one of postgres, mysql, sqlite"), "{said}");
}

/// `--ddl` is PostgreSQL DDL. It is refused with `--dialect mysql`, and so it is with a pair
/// whose header says MySQL; a header that says PostgreSQL goes with it.
#[test]
fn a_header_that_names_mysql_or_sqlite_does_not_go_with_ddl() {
    let dir = scratch("ddl");
    let out = dir.join("out.json");
    let schema = write(&dir, "schema.sql", "CREATE TABLE staff (id INTEGER PRIMARY KEY, name VARCHAR(20));\n");
    let schema = schema.to_string_lossy();
    let queries = "SELECT name FROM staff WHERE id = 1;\nSELECT name FROM staff WHERE 1 = id;\n";
    for dialect in ["mysql", "sqlite"] {
        let file = write(&dir, "pair.sql", &headed(dialect, queries));
        let said = refused(&["--ddl", &schema], &file, &out);
        assert!(said.contains(&format!("a pair written in {dialect}")), "{said}");
        assert!(said.contains("--ddl"), "{said}");
    }
    let file = write(&dir, "pair.sql", &headed("postgres", queries));
    let (_, json) = plan(&["--ddl", &schema], &file, &out);
    assert_eq!(dialect_of(&json), None);
}
