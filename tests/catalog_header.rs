// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! `sqleq-frontend` reads a pair file's `-- catalog:` header (issue #519).
//!
//! The header was read by `sqleq-check` alone, which turned it into `--infer` or `--infer-seeded`.
//! Run by hand on a file headed `-- catalog: inferred`, the frontend lowered the pair against the
//! declared catalog: a pair with a `$N` was refused though the file said how to read it, and a
//! pair without one got another plan than the one `sqleq-check` judged. The file's own word now
//! decides, read by the one reader `sqleq-check` reads it with
//! ([`sqleq::check::inputs::single_file_catalog`]): the header, then the flag, then the declared
//! catalog; the two against each other are a usage error, and so is a header that names none of
//! the three catalogs.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_sqleq-frontend");

const STAFF: &str = "CREATE TABLE staff (id INTEGER PRIMARY KEY, name TEXT);\n";

/// The first pair of #519. Under the declared catalog a `$N` is refused: no DDL says its type.
const BY_ID: &str = "SELECT name FROM staff WHERE id = $1;\n\
                     SELECT name FROM staff WHERE $1 = id;\n";

/// The second pair of #519. It lowers under every catalog, and not to one plan: the declared one
/// carries the key, which the inferred one is not told.
const DISTINCT: &str = "SELECT id FROM staff;\n\
                        SELECT DISTINCT id FROM staff;\n";

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("catalog-header-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    path
}

fn headed(catalog: &str, pair: &str) -> String {
    format!("-- a pair\n-- catalog: {catalog}\n{pair}")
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

/// A run that must end with `code` and no plan, and what it said: 2 is a usage error, 1 a pair
/// the frontend refuses to lower.
#[track_caller]
fn no_plan(code: i32, flags: &[&str], input: &Path, out: &Path) -> String {
    let got = run(flags, input, out);
    assert_eq!(got.status.code(), Some(code), "{flags:?} {}: {got:?}", input.display());
    assert!(!out.exists(), "a plan was written beside an error");
    String::from_utf8_lossy(&got.stderr).into_owned()
}

/// The key and the nullability the plan has of its first table: what the declared catalog reads
/// off the DDL, and the inferred one is not told.
fn key_and_nullable(plan: &serde_json::Value) -> (String, String) {
    let table = &plan["schemas"][0];
    (table["key"].to_string(), table["nullable"].to_string())
}

/// The header is enough for a pair with a parameter: it is lowered, to the plan the flag gives for
/// the same text. Before #519 it was refused unless the flag was repeated on the command line.
#[test]
fn a_pair_with_a_parameter_is_lowered_as_its_header_says() {
    let dir = scratch("parameter");
    let out = dir.join("out.json");
    let pair = format!("{STAFF}{BY_ID}");
    let bare = write(&dir, "bare.sql", &pair);
    let said = no_plan(1, &[], &bare, &out);
    assert!(said.contains("Placeholder"), "{said}");
    for (catalog, flag) in [("inferred", "--infer"), ("inferred-seeded", "--infer-seeded")] {
        let file = write(&dir, "headed.sql", &headed(catalog, &pair));
        let (by_header, _) = plan(&[], &file, &out);
        // The flag that agrees changes nothing.
        let (with_both, _) = plan(&[flag], &file, &out);
        assert_eq!(by_header, with_both, "{catalog}");
        // And the header says what the flag says of a file that has none.
        let (by_flag, _) = plan(&[flag], &bare, &out);
        assert_eq!(by_header, by_flag, "{catalog}");
    }
    // A header that names the declared catalog is the same as none: the pair is refused as it was.
    let said = no_plan(1, &[], &write(&dir, "declared.sql", &headed("declared", &pair)), &out);
    assert!(said.contains("Placeholder"), "{said}");
}

/// A pair that lowers under every catalog is lowered to the plan of the one its header names. The
/// declared plan has the key, and a prover proves the pair from it; the inferred plan has none.
#[test]
fn the_plan_is_of_the_catalog_the_header_names_and_not_of_the_declared_one() {
    let dir = scratch("distinct");
    let out = dir.join("out.json");
    let pair = format!("{STAFF}{DISTINCT}");
    let bare = write(&dir, "bare.sql", &pair);
    let (declared, json) = plan(&[], &bare, &out);
    assert_eq!(key_and_nullable(&json), ("[[0]]".to_string(), "[false,true]".to_string()), "{declared}");

    let (inferred, json) = plan(&[], &write(&dir, "inferred.sql", &headed("inferred", &pair)), &out);
    assert_eq!(key_and_nullable(&json), ("[]".to_string(), "[true]".to_string()), "{inferred}");
    assert_ne!(inferred, declared);
    assert_eq!(inferred, plan(&["--infer"], &bare, &out).0);

    // The seeded catalog is the declared one as far as the tables go.
    let (seeded, json) = plan(&[], &write(&dir, "seeded.sql", &headed("inferred-seeded", &pair)), &out);
    assert_eq!(key_and_nullable(&json), ("[[0]]".to_string(), "[false,true]".to_string()), "{seeded}");
    assert_eq!(seeded, plan(&["--infer-seeded"], &bare, &out).0);

    // And a header that says `declared` is the same as none.
    assert_eq!(plan(&[], &write(&dir, "declared.sql", &headed("declared", &pair)), &out).0, declared);
}

/// A flag for another catalog than the header names is refused, and the refusal names both: one of
/// the two is wrong, and the frontend does not pick. A header that says `declared` is one too.
#[test]
fn a_flag_against_the_header_is_a_usage_error_that_names_both() {
    let dir = scratch("against");
    let out = dir.join("out.json");
    for (catalog, flag, asked) in [
        ("inferred", "--infer-seeded", "inferred-seeded"),
        ("inferred-seeded", "--infer", "inferred"),
        ("declared", "--infer", "inferred"),
        ("declared", "--infer-seeded", "inferred-seeded"),
    ] {
        for queries in [BY_ID, DISTINCT] {
            let file = write(&dir, "pair.sql", &headed(catalog, &format!("{STAFF}{queries}")));
            let said = no_plan(2, &[flag], &file, &out);
            assert!(said.contains(&format!("`catalog: {catalog}`")), "{said}");
            assert!(said.contains(&format!("`{flag}` asks for the {asked} catalog")), "{said}");
            assert!(said.contains("pair.sql"), "{said}");
        }
    }
}

/// A header that names no catalog is an error, with or without a flag: lowered against the
/// declared catalog, or against the flag's, the plan would be one the file did not ask for.
#[test]
fn a_header_that_names_no_catalog_is_an_error_and_not_a_comment() {
    let dir = scratch("guessed");
    let out = dir.join("out.json");
    let file = write(&dir, "pair.sql", &headed("guessed", &format!("{STAFF}{DISTINCT}")));
    for flags in [&[][..], &["--infer"][..], &["--infer-seeded"][..]] {
        let said = no_plan(2, flags, &file, &out);
        assert!(said.contains("pair.sql: `catalog: guessed` is not one of declared, inferred, inferred-seeded"), "{said}");
    }
}

/// With `--ddl` the tables come from another file, and the header is still the pair file's: the
/// pair is lowered against the catalog it names, and a flag against it is refused.
#[test]
fn the_header_is_read_where_the_tables_come_from_a_schema_file() {
    let dir = scratch("ddl");
    let out = dir.join("out.json");
    let schema = write(&dir, "schema.sql", STAFF);
    let schema = schema.to_string_lossy();
    let bare = write(&dir, "bare.sql", BY_ID);
    let said = no_plan(1, &["--ddl", &schema], &bare, &out);
    assert!(said.contains("Placeholder"), "{said}");
    for (catalog, flag, other) in [("inferred", "--infer", "--infer-seeded"), ("inferred-seeded", "--infer-seeded", "--infer")] {
        let file = write(&dir, "headed.sql", &headed(catalog, BY_ID));
        let (by_header, _) = plan(&["--ddl", &schema], &file, &out);
        let (by_flag, _) = plan(&["--ddl", &schema, flag], &bare, &out);
        assert_eq!(by_header, by_flag, "{catalog}");
        let said = no_plan(2, &["--ddl", &schema, other], &file, &out);
        assert!(said.contains(&format!("`catalog: {catalog}`")), "{said}");
        assert!(said.contains(&format!("`{other}`")), "{said}");
    }
}

/// `sqleq-check` reads the same line and runs the frontend with the flag it names, whatever
/// `--catalog` the run has: that is a default for the files that say nothing. So the frontend is
/// never handed a flag against the header it reads, and a headed file lowers under every run.
#[test]
fn sqleq_check_lowers_a_headed_pair_whatever_catalog_the_run_names() {
    let dir = scratch("check");
    let report = dir.join("report.json");
    for (header, queries) in [("inferred", BY_ID), ("inferred-seeded", BY_ID), ("declared", DISTINCT)] {
        let file = write(&dir, "pair.sql", &headed(header, &format!("{STAFF}{queries}")));
        for of_the_run in ["declared", "inferred", "inferred-seeded"] {
            let _ = std::fs::remove_file(&report);
            let got = Command::new(env!("CARGO_BIN_EXE_sqleq-check"))
                .args(["--expect", "report-only", "--axes", "frontend", "-j", "1", "--frontend", BIN])
                .args(["--catalog", of_the_run, "--json"])
                .arg(&report)
                .arg(&file)
                .current_dir(&dir)
                .output()
                .unwrap();
            assert!(got.status.success(), "`catalog: {header}`, --catalog {of_the_run}: {got:?}");
            let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&report).unwrap()).unwrap();
            let case = &json["cases"][0];
            assert_eq!(case["status"], "lowered", "`catalog: {header}`, --catalog {of_the_run}: {}", case["message"]);
        }
    }
}

/// The MySQL and SQLite dialects read their schema from the pair's `CREATE TABLE`s and have no
/// inferred catalog. A header that asks for one is refused as the flag is, and is not passed over
/// to give the declared plan; a header that says `declared` asks for what they do.
#[test]
fn a_mysql_or_sqlite_pair_whose_header_asks_for_inference_is_refused_as_the_flag_is() {
    let dir = scratch("dialects");
    let out = dir.join("out.json");
    let pair = format!("{STAFF}{DISTINCT}");
    for (dialect, database) in [("mysql", "MySQL"), ("sqlite", "SQLite")] {
        let reason = format!("type inference in the {database} dialect");
        let lines = |catalog: &str| format!("-- dialect: {dialect}\n-- catalog: {catalog}\n{pair}");
        for catalog in ["inferred", "inferred-seeded"] {
            let said = no_plan(1, &[], &write(&dir, "pair.sql", &lines(catalog)), &out);
            assert!(said.contains(&reason), "{dialect}, {catalog}: {said}");
        }
        let by_flag = write(&dir, "flag.sql", &format!("-- dialect: {dialect}\n{pair}"));
        let said = no_plan(1, &["--infer"], &by_flag, &out);
        assert!(said.contains(&reason), "{dialect}: {said}");
        let (declared, _) = plan(&[], &write(&dir, "pair.sql", &lines("declared")), &out);
        assert_eq!(declared, plan(&[], &by_flag, &out).0, "{dialect}");
    }
}
