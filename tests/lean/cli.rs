// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The command line: each pair file gets a record of its own, and one that says it is written
//! for another database than PostgreSQL is not read (issue #509). Runs no Lean
//! (`--translate-only`).

use std::path::PathBuf;
use std::process::Command;

const PAIR: &str = "\
create table events (id bigint, kind text);
INSERT INTO events (id, kind) VALUES ($1, $2), ($3, $4);
INSERT INTO events (id, kind) SELECT * FROM unnest($1::bigint[], $2::text[]);
";

fn lean() -> Command {
    Command::new(env!("CARGO_BIN_EXE_sqleq-lean"))
}

#[test]
fn two_pair_files_with_one_name_are_not_one_record() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("lean-cli-{}", std::process::id()));
    let (d1, d2) = (dir.join("d1"), dir.join("d2"));
    for d in [&d1, &d2] {
        std::fs::create_dir_all(d).unwrap();
        std::fs::write(d.join("x.sql"), PAIR).unwrap();
    }
    // Keyed by file name, the second record would overwrite the first.
    let out = lean().arg("--translate-only").arg(&d1).arg(&d2).output().unwrap();
    assert_eq!(out.status.code(), Some(2), "stdout: {}", String::from_utf8_lossy(&out.stdout));
    assert!(String::from_utf8_lossy(&out.stderr).contains("--full-names"));
    // Keyed by path, both are kept.
    let out = lean().arg("--translate-only").arg("--full-names").arg(&d1).arg(&d2).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let records: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(records.len(), 2, "{records:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// sqleq-lean reads a pair as PostgreSQL. A file whose `-- dialect:` header names another dialect
/// was parsed as PostgreSQL all the same, and the record was about a pair nobody wrote; it is now
/// `unsupported`, in the words the check's Lean axis has for such a pair, and nothing of it is
/// parsed. A dialect there is no reading of is read as PostgreSQL only when the run says so.
#[test]
fn a_pair_file_that_names_another_dialect_is_unsupported_and_not_parsed() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("lean-cli-dialect-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let records = |args: &[&str]| -> serde_json::Map<String, serde_json::Value> {
        let out = lean().arg("--translate-only").args(args).arg(&dir).output().unwrap();
        assert_eq!(out.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice(&out.stdout).unwrap()
    };
    std::fs::write(dir.join("plain.sql"), PAIR).unwrap();
    std::fs::write(dir.join("pg.sql"), format!("-- dialect: postgres\n{PAIR}")).unwrap();
    // Text PostgreSQL's parser does not read: the file is not parsed, so the record is the
    // dialect's and not a parse error.
    std::fs::write(dir.join("lite.sql"), format!("-- dialect: sqlite\n{PAIR}SELECT `a` FROM [t];\n")).unwrap();
    std::fs::write(dir.join("my.sql"), format!("-- dialect: mysql\n{PAIR}")).unwrap();
    std::fs::write(dir.join("spark.sql"), format!("-- dialect: spark\n{PAIR}")).unwrap();
    let got = records(&[]);
    assert_eq!(got.len(), 5, "{got:?}");
    for name in ["plain.sql", "pg.sql"] {
        assert_eq!(got[name]["verdict"], "translated", "{name}: {}", got[name]);
    }
    for (name, dialect) in [("lite.sql", "sqlite"), ("my.sql", "mysql"), ("spark.sql", "spark")] {
        assert_eq!(got[name]["verdict"], "unsupported", "{name}: {}", got[name]);
        assert_eq!(got[name]["reason"], sqleq::check::axes::lean::reads_postgres_only(dialect), "{name}");
    }
    // `--other-dialects-as postgres` reads the last, and neither of the other two.
    let got = records(&["--other-dialects-as", "postgres"]);
    assert_eq!(got["spark.sql"]["verdict"], "translated", "{}", got["spark.sql"]);
    for name in ["lite.sql", "my.sql"] {
        assert_eq!(got[name]["verdict"], "unsupported", "{name}: {}", got[name]);
    }
    // A line meant as the header and not read as one is an error, as it is to sqleq-check.
    std::fs::write(dir.join("bad.sql"), format!("-- Dialect: mysql\n{PAIR}")).unwrap();
    let out = lean().arg("--translate-only").arg(&dir).output().unwrap();
    assert_eq!(out.status.code(), Some(2), "stdout: {}", String::from_utf8_lossy(&out.stdout));
    assert!(String::from_utf8_lossy(&out.stderr).contains("names a dialect and is not the header that is read"));
    std::fs::remove_dir_all(&dir).unwrap();
}
