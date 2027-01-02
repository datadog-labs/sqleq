// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The executable's own behaviour: `csv` mode keeps every row and writes beside its input
//! (issues #63, #67), `file` mode reads an `ALTER TABLE` as DDL (issue #64) and cuts statements
//! where Postgres does (issue #93), and the engine is Postgres unless it is told otherwise. Each test runs on both engines, Postgres only where a
//! PostgreSQL 17 is there to run on (always, when `$SQLEQ_PG_REQUIRED` says one must be).
//! A pair file's `-- dialect:` header is one of the things that tell it otherwise (issue #509).

use std::path::{Path, PathBuf};
use std::process::Command;

use sqleq::check::axes::fuzz::{fuzz_one, Pair};

const BIN: &str = env!("CARGO_BIN_EXE_sqleq-fuzz");

/// A fresh directory under the target directory, so nothing is written outside the build tree.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("cli-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The engines to test on: DuckDB, and Postgres where it can run.
fn engines() -> Vec<&'static str> {
    let found = sqleq::fuzz::pg::bin_dir().and_then(|b| sqleq::fuzz::pg::version(&b).map(|_| ()));
    match found {
        Ok(()) => vec!["duckdb", "postgres"],
        Err(_) if std::env::var_os("SQLEQ_PG_REQUIRED").is_some() => vec!["duckdb", "postgres"],
        Err(e) => {
            eprintln!("postgres engine skipped: {e}");
            vec!["duckdb"]
        }
    }
}

const DDL: &str = "create table t (id INTEGER, a INTEGER, unique (id))";

fn corpus(dir: &Path) -> PathBuf {
    let rows = [
        ("SELECT id FROM t WHERE a = 1", "SELECT id FROM t WHERE 1 = a"),
        (
            "SELECT id FROM t WHERE a = $4294967296",
            "SELECT id FROM t WHERE a = $4294967296",
        ),
        ("SELECT id FROM t", "SELECT id FROM t WHERE a > 0"),
    ];
    let mut w = csv::Writer::from_path(dir.join("corpus.csv")).unwrap();
    for (a, b) in rows {
        w.write_record([a, b, DDL]).unwrap();
    }
    w.flush().unwrap();
    std::fs::write(dir.join("names.txt"), "row0\nrow1\nrow2\n").unwrap();
    dir.join("corpus.csv")
}

fn verdicts(path: &Path) -> serde_json::Map<String, serde_json::Value> {
    let text = std::fs::read_to_string(path).unwrap();
    match serde_json::from_str(&text).unwrap() {
        serde_json::Value::Object(m) => m,
        other => panic!("{other}"),
    }
}

/// One row that cannot be tested must not cost the others their verdicts. With one worker the row
/// after it used to be missing, and the run still exited 0.
#[test]
fn csv_mode_gives_every_row_a_verdict() {
    for engine in engines() {
        for jobs in ["1", "2"] {
            let dir = scratch(&format!("rows-{engine}-{jobs}"));
            let corpus = corpus(&dir);
            let out = dir.join("out.json");
            let st = Command::new(BIN)
                .args(["csv"])
                .arg(&corpus)
                .arg(dir.join("names.txt"))
                .arg(&out)
                .args(["--jobs", jobs, "--trials", "20", "--engine", engine])
                .output()
                .unwrap();
            assert!(st.status.success(), "{engine}: {st:?}");
            let v = verdicts(&out);
            assert_eq!(v.len(), 3, "{engine}, jobs {jobs}: {v:?}");
            let label = |k: &str| v[k]["verdict"].as_str().unwrap().to_string();
            assert!(label("row1").starts_with("ERROR:"), "{engine}: {v:?}");
            assert_eq!(label("row2"), "NOT-EQUIVALENT", "{engine}");
        }
    }
}

/// Without an output path the verdicts land beside the corpus, not at one fixed path every run
/// shares.
#[test]
fn csv_mode_writes_beside_its_input_by_default() {
    for engine in engines() {
        let dir = scratch(&format!("default-out-{engine}"));
        let corpus = corpus(&dir);
        let st = Command::new(BIN)
            .args(["csv"])
            .arg(&corpus)
            .arg(dir.join("names.txt"))
            .args(["--trials", "5", "--engine", engine])
            .output()
            .unwrap();
        assert!(st.status.success(), "{engine}: {st:?}");
        assert_eq!(verdicts(&dir.join("corpus.fuzz.json")).len(), 3, "{engine}");
    }
}

/// `ALTER TABLE` belongs to the schema, so a pair file carrying one has two statements, not three.
#[test]
fn file_mode_reads_alter_table_as_ddl() {
    for engine in engines() {
        let dir = scratch(&format!("alter-{engine}"));
        let pair = alter_pair(&dir);
        let st = Command::new(BIN)
            .arg("file")
            .arg(&pair)
            .args(["--engine", engine])
            .output()
            .unwrap();
        assert!(st.status.success(), "{engine}: {st:?}");
        assert_eq!(
            String::from_utf8_lossy(&st.stdout).lines().next(),
            Some("NO-COUNTEREXAMPLE"),
            "{engine}"
        );
    }
}

fn alter_pair(dir: &Path) -> PathBuf {
    let pair = dir.join("pair.sql");
    std::fs::write(
        &pair,
        "-- a pair\ncreate table t (id INTEGER NOT NULL, a INTEGER);\n\
         alter table t add primary key (id);\n\
         SELECT id FROM t;\nSELECT DISTINCT id FROM t;\n",
    )
    .unwrap();
    pair
}

/// File mode cuts a pair file where Postgres cuts it (issue #93): a `;` inside a function's
/// dollar-quoted body, an `E'…'` string with an escaped quote, or a nested comment ends no
/// statement. Cut at those, the file had too many queries, or two pieces of queries that ran as a
/// pair. Text that does not lex is an error, not cut on every `;`.
#[test]
fn file_mode_cuts_where_postgres_cuts() {
    for engine in engines() {
        let dir = scratch(&format!("cuts-{engine}"));
        let pair = dir.join("pair.sql");
        std::fs::write(
            &pair,
            "create table \"t\" (\"id\" INTEGER PRIMARY KEY, \"s\" TEXT);\n\
             create function \"inc\"(\"x\" INTEGER) returns INTEGER language sql immutable \
             as $$ SELECT \"x\" + 1; $$;\n\
             SELECT \"id\" FROM \"t\" WHERE \"s\" <> E'a\\';b' /* outer /* inner */ still a comment; */;\n\
             SELECT \"id\" FROM \"t\" WHERE E'a\\';b' <> \"s\";\n",
        )
        .unwrap();
        let st = Command::new(BIN)
            .arg("file")
            .arg(&pair)
            .args(["--engine", engine, "--trials", "20"])
            .output()
            .unwrap();
        assert!(st.status.success(), "{engine}: {st:?}");
        assert_eq!(
            String::from_utf8_lossy(&st.stdout).lines().next(),
            Some("NO-COUNTEREXAMPLE"),
            "{engine}"
        );

        std::fs::write(
            &pair,
            "create table t (id INTEGER);\nSELECT id FROM t;\nSELECT id FROM t /* unterminated;\n",
        )
        .unwrap();
        let st = Command::new(BIN)
            .arg("file")
            .arg(&pair)
            .args(["--engine", engine])
            .output()
            .unwrap();
        assert!(!st.status.success(), "{engine}: {st:?}");
        let err = String::from_utf8_lossy(&st.stderr);
        assert!(err.contains("cannot cut"), "{engine}: {err}");
    }
}

/// Issue #472. What `sqleq-check` records of a pair the program answers with an error: the engine
/// refuses a query, the queries raise on the rows, or the pair is not read. The driver of
/// `bench/suite` is held to the same rows (`test_drivers_sqleq_qed_spes.py`).
#[test]
fn an_error_says_whether_the_engine_refused_a_query() {
    if !engines().contains(&"postgres") {
        return;
    }
    let pair = scratch("errors").join("pair.sql");
    let cases: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("../data/fuzz_errors.json")).unwrap();
    for c in &cases {
        let why = &c["why"];
        std::fs::write(&pair, c["pair"].as_str().unwrap()).unwrap();
        let path = pair.to_string_lossy();
        let said = fuzz_one(BIN, Pair::File(&path), 60.0, 0, None, sqleq::Dialect::Postgres, true);
        assert_eq!(said.word, "error", "{why}");
        // The file is named by its whole path, which is this machine's.
        assert_eq!(said.note.replace(&*path, "pair.sql"), c["f_note"].as_str().unwrap(), "{why}");
        assert_eq!(said.raw.unwrap_or_default(), c["f_raw"], "{why}");
    }
}

/// With no `--engine` the pair runs on Postgres; `$SQLEQ_FUZZ_ENGINE` picks DuckDB. Each says which.
#[test]
fn the_engine_is_postgres_unless_told_otherwise() {
    if !engines().contains(&"postgres") {
        return;
    }
    let dir = scratch("default-engine");
    let pair = alter_pair(&dir);
    let run = |env: Option<&str>| {
        let mut cmd = Command::new(BIN);
        cmd.arg("file").arg(&pair).env_remove("SQLEQ_FUZZ_ENGINE");
        if let Some(e) = env {
            cmd.env("SQLEQ_FUZZ_ENGINE", e);
        }
        let st = cmd.output().unwrap();
        assert!(st.status.success(), "{st:?}");
        String::from_utf8_lossy(&st.stdout).into_owned()
    };
    let default = run(None);
    assert!(
        default.lines().any(|l| l.starts_with("engine: postgres 17.")),
        "{default}"
    );
    let duck = run(Some("duckdb"));
    assert!(duck.lines().any(|l| l.starts_with("engine: duckdb ")), "{duck}");
}

/// A pair file headed `-- dialect: <name>`, over [`alter_pair`]'s statements.
fn headed_pair(dir: &Path, dialect: &str) -> PathBuf {
    let pair = dir.join(format!("{dialect}.sql"));
    std::fs::write(
        &pair,
        format!(
            "-- a pair\n-- dialect: {dialect}\ncreate table t (id INTEGER NOT NULL, a INTEGER);\n\
             alter table t add primary key (id);\n\
             SELECT id FROM t;\nSELECT DISTINCT id FROM t;\n"
        ),
    )
    .unwrap();
    pair
}

/// `sqleq-fuzz file` on `pair`, with `$SQLEQ_FUZZ_ENGINE` as `env` says and `--engine` as `flag`
/// says: the exit code, the standard output and the standard error.
fn file_mode(pair: &Path, env: Option<&str>, flag: Option<&str>) -> (Option<i32>, String, String) {
    let mut cmd = Command::new(BIN);
    cmd.arg("file").arg(pair).env_remove("SQLEQ_FUZZ_ENGINE");
    if let Some(e) = env {
        cmd.env("SQLEQ_FUZZ_ENGINE", e);
    }
    if let Some(e) = flag {
        cmd.args(["--engine", e]);
    }
    let st = cmd.output().unwrap();
    (
        st.status.code(),
        String::from_utf8_lossy(&st.stdout).into_owned(),
        String::from_utf8_lossy(&st.stderr).into_owned(),
    )
}

/// The file's own word on its dialect picks the engine (issue #509). A file headed
/// `-- dialect: sqlite` ran on Postgres, whose verdict is no fact about the pair; it now runs on
/// SQLite, whatever the default is, or not at all where this build has no SQLite. A header that
/// names PostgreSQL leaves the engine in force alone where that engine runs PostgreSQL's pairs,
/// which DuckDB does.
#[test]
fn a_pair_files_header_picks_its_engine_over_the_default() {
    let dir = scratch("header-engine");
    let lite = headed_pair(&dir, "sqlite");
    for env in [None, Some("postgres"), Some("duckdb")] {
        let (code, out, err) = file_mode(&lite, env, None);
        if cfg!(feature = "sqlite") {
            assert_eq!(code, Some(0), "{env:?}: {err}");
            assert!(out.lines().any(|l| l.starts_with("engine: sqlite ")), "{env:?}: {out}");
        } else {
            // The engine was named from the header, and this build has not got it: an error that
            // says so, where there was a verdict of Postgres's.
            assert_eq!(code, Some(1), "{env:?}: {out}");
            assert!(err.contains("the SQLite engine is not in this build"), "{env:?}: {err}");
            assert!(!out.contains("engine: "), "{env:?}: {out}");
        }
    }
    let pg = headed_pair(&dir, "postgres");
    let (code, out, err) = file_mode(&pg, Some("duckdb"), None);
    assert_eq!(code, Some(0), "{err}");
    assert!(out.lines().any(|l| l.starts_with("engine: duckdb ")), "{out}");
    // A default for another dialect's pairs is no word on this file: the header's engine runs.
    if engines().contains(&"postgres") {
        let (code, out, err) = file_mode(&pg, Some("mysql"), None);
        assert_eq!(code, Some(0), "{err}");
        assert!(out.lines().any(|l| l.starts_with("engine: postgres 17.")), "{out}");
    }
}

/// `--engine` is a statement about the pair, as its header is. The two against each other are a
/// usage error, exit 2, that names both, and nothing is run. A header that names a dialect no
/// engine reads is run as `--engine` says, and is an error without one, whatever
/// `$SQLEQ_FUZZ_ENGINE` is: that is a default, set for no file at all.
#[test]
fn an_engine_named_against_the_header_is_a_usage_error() {
    let dir = scratch("header-against");
    let lite = headed_pair(&dir, "sqlite");
    for (flag, written) in [("postgres", "postgres"), ("duckdb", "postgres"), ("mysql", "mysql")] {
        let (code, out, err) = file_mode(&lite, None, Some(flag));
        assert_eq!(code, Some(2), "{flag}: {out}{err}");
        assert!(out.is_empty(), "{flag}: {out}");
        assert!(err.contains("`dialect: sqlite`"), "{flag}: {err}");
        assert!(err.contains(&format!("`--engine {flag}` is for a pair written in {written}")), "{flag}: {err}");
    }
    let mine = headed_pair(&dir, "mysql");
    let (code, _, err) = file_mode(&mine, None, Some("duckdb"));
    assert_eq!(code, Some(2), "{err}");
    assert!(err.contains("`dialect: mysql`") && err.contains("`--engine duckdb`"), "{err}");

    let spark = headed_pair(&dir, "spark");
    for env in [None, Some("duckdb")] {
        let (code, out, err) = file_mode(&spark, env, None);
        assert_eq!(code, Some(2), "{env:?}: {out}{err}");
        assert!(err.contains("`dialect: spark` is a dialect there is no reading of"), "{env:?}: {err}");
        assert!(err.contains("`--engine`"), "{env:?}: {err}");
    }
    let (code, out, err) = file_mode(&spark, None, Some("duckdb"));
    assert_eq!(code, Some(0), "{err}");
    assert!(out.lines().any(|l| l.starts_with("engine: duckdb ")), "{out}");

    // An engine that agrees with the header is the engine, and DuckDB agrees with PostgreSQL's.
    let pg = headed_pair(&dir, "postgres");
    let (code, out, err) = file_mode(&pg, None, Some("duckdb"));
    assert_eq!(code, Some(0), "{err}");
    assert!(out.lines().any(|l| l.starts_with("engine: duckdb ")), "{out}");

    // A line meant as the header and not read as one is an error too, not a comment.
    let misspelled = dir.join("misspelled.sql");
    std::fs::write(&misspelled, "-- Dialect: sqlite\ncreate table t (id INTEGER);\nSELECT id FROM t;\nSELECT id FROM t;\n").unwrap();
    let (code, _, err) = file_mode(&misspelled, None, Some("duckdb"));
    assert_eq!(code, Some(2), "{err}");
    assert!(err.contains("names a dialect and is not the header that is read"), "{err}");
}
