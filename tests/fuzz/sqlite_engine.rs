// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! `sqleq-fuzz --engine sqlite`: a pair as SQLite 3.55.0 runs it.
//!
//! The first test is the reason the engine exists: pairs that Postgres and SQLite answer
//! differently, each run on both, so that a verdict of this engine is shown to be SQLite's. The
//! rest hold the engine to what its module says of it: rows of the kinds their columns declare,
//! SQLite's own equality deciding what differs, a float compared as a number, rows the DDL
//! allows, the clock not read, no value SQLite chose taken for a difference, and nothing run
//! that was not read as a `SELECT` over the pair's own tables.
//!
//! The engine is compiled in, so the tests need no server. The Postgres half of the first test
//! starts a private cluster and is skipped without a PostgreSQL 17, unless `$SQLEQ_PG_REQUIRED`
//! is set.

use std::path::PathBuf;
use std::process::Command;

use sqleq::fuzz::lite::{self, test_pair_sqlite, test_pair_sqlite_sorted};
use sqleq::fuzz::pg::{self, test_pair_pg, Outcome};
use sqleq::fuzz::{Config, Verdict};

const BIN: &str = env!("CARGO_BIN_EXE_sqleq-fuzz");

/// The budget `sqleq-check` passes.
const CFG: Config = Config {
    trials: 120,
    nrows: 5,
    seed: 0,
    further: None,
};

/// The engine.
struct Lite(lite::Session);

impl Lite {
    fn open() -> Lite {
        Lite(lite::Session::open().expect("the SQLite this build compiles"))
    }

    fn outcome(&self, a: &str, b: &str, ddl: &str) -> Outcome {
        test_pair_sqlite(&self.0, a, b, ddl, CFG)
    }

    fn label(&self, a: &str, b: &str, ddl: &str) -> String {
        self.outcome(a, b, ddl).verdict.label()
    }

    #[track_caller]
    fn expect(&self, a: &str, b: &str, ddl: &str, want: &str) {
        let got = self.outcome(a, b, ddl).verdict;
        let label = got.label();
        let more = match &got {
            Verdict::NotEquivalent(ce) | Verdict::NotEquivalentOrder(ce) => ce.clone(),
            other => other.partial().map(|(ok, why)| format!("{ok} trials, then: {why}")).unwrap_or_default(),
        };
        assert_eq!(kind(&label), want, "{label}  {more}\n  A: {a}\n  B: {b}\n  DDL: {ddl}");
    }

    /// The pair's label where it is refused, which must start with `want`.
    #[track_caller]
    fn refused(&self, a: &str, b: &str, ddl: &str, want: &str) {
        let got = self.label(a, b, ddl);
        assert!(got.starts_with(want), "{got}, not {want}\n  A: {a}\n  B: {b}\n  DDL: {ddl}");
    }

    /// The pair's label with the two lists read by the columns given, `a`'s then `b`'s, from 0.
    #[track_caller]
    fn expect_sorted(&self, a: &str, b: &str, ddl: &str, columns: [Option<&[usize]>; 2], width: usize, want: &str) {
        let keys = |c: Option<&[usize]>| c.map(|c| sqleq::SortKeys { columns: c.to_vec(), width });
        let got = test_pair_sqlite_sorted(&self.0, a, b, ddl, CFG, &[keys(columns[0]), keys(columns[1])]).verdict.label();
        assert_eq!(kind(&got), want, "{got}\n  A: {a}\n  B: {b}\n  DDL: {ddl}");
    }

    /// The instance a counterexample of the pair is.
    #[track_caller]
    fn witness(&self, a: &str, b: &str, ddl: &str) -> String {
        match self.outcome(a, b, ddl).verdict {
            Verdict::NotEquivalent(ce) => ce,
            other => panic!("{}\n  A: {a}\n  B: {b}", other.label()),
        }
    }
}

/// The part of a label before its `:`.
fn kind(label: &str) -> String {
    label.split(':').next().unwrap_or_default().to_string()
}

/// A private Postgres to ask the same pairs of, or `None` when no PostgreSQL is there.
fn postgres() -> Option<(pg::Server, postgres::Client)> {
    let server = match pg::Server::start(1) {
        Ok(s) => s,
        Err(e) if std::env::var_os("SQLEQ_PG_REQUIRED").is_none() => {
            eprintln!("Postgres half skipped, no PostgreSQL {}: {e}", pg::MAJOR);
            return None;
        }
        Err(e) => panic!("{e}"),
    };
    let client = server.worker(0).expect("connect");
    Some((server, client))
}

const SAME: &str = "NO-COUNTEREXAMPLE";
const DIFFER: &str = "NOT-EQUIVALENT";

const NUMBERS: &str = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER NOT NULL)";
const NULLABLE: &str = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER)";
const STRINGS: &str = "CREATE TABLE t (id INTEGER PRIMARY KEY, s TEXT NOT NULL)";
const FLOATS: &str = "CREATE TABLE t (id INTEGER PRIMARY KEY, f REAL NOT NULL)";
const DATES: &str = "CREATE TABLE t (id INTEGER PRIMARY KEY, d DATE, ts DATETIME)";
/// Every kind a typed row has, and no key.
const MIXED: &str = "CREATE TABLE t (a INTEGER, b BIGINT, f REAL, s TEXT, v VARCHAR(3), d DATE, ts DATETIME)";

/// Each pair is equivalent to one of the two databases and not to the other. `(a, b, ddl,
/// SQLite's answer, Postgres's)`. Then what Postgres does not run at all.
#[test]
fn a_pair_is_read_as_sqlite_reads_it() {
    let lite = Lite::open();
    let mut pg = postgres();
    for (a, b, ddl, on_sqlite, on_postgres) in [
        // `LIKE` does not tell `a` from `A` to SQLite, and does to Postgres.
        (
            "SELECT id FROM t WHERE s LIKE 'A%'",
            "SELECT id FROM t WHERE s LIKE 'a%'",
            "CREATE TABLE t (id INTEGER PRIMARY KEY, s VARCHAR(5) NOT NULL)",
            SAME,
            DIFFER,
        ),
        // A NULL sorts first to SQLite and last to Postgres.
        (
            "SELECT id FROM t ORDER BY a, id LIMIT 1",
            "SELECT id FROM t ORDER BY a IS NULL, a, id LIMIT 1",
            NULLABLE,
            DIFFER,
            SAME,
        ),
        (
            "SELECT id FROM t ORDER BY a, id LIMIT 1",
            "SELECT id FROM t ORDER BY a IS NOT NULL, a, id LIMIT 1",
            NULLABLE,
            SAME,
            DIFFER,
        ),
    ] {
        lite.expect(a, b, ddl, on_sqlite);
        if let Some((_, client)) = &mut pg {
            let got = test_pair_pg(client, a, b, ddl, CFG).verdict.label();
            assert_eq!(kind(&got), on_postgres, "on Postgres: {got}\n  A: {a}\n  B: {b}");
        }
    }
    // A division by zero is NULL, and so is a remainder.
    lite.expect("SELECT id, a / (a - a), a % 0 FROM t", "SELECT id, NULL, NULL FROM t", NUMBERS, SAME);
    lite.expect("SELECT id FROM t WHERE 7 / a > 0 OR a = 0", "SELECT id FROM t WHERE a BETWEEN 1 AND 7", NUMBERS, DIFFER);
    // A string column against a number: the number is compared as its text, so `'1'` is it and
    // `'01'` and `'1.0'` are not. Two values no column gives a kind to are of two kinds.
    lite.expect("SELECT id FROM t WHERE s = 1", "SELECT id FROM t WHERE s = '1'", STRINGS, SAME);
    lite.expect("SELECT id FROM t WHERE s = 1", "SELECT id FROM t WHERE s IN ('1', '01')", STRINGS, DIFFER);
    lite.expect("SELECT id FROM t WHERE '1' = 1", "SELECT id FROM t WHERE 1 = 0", STRINGS, SAME);
    // An integer column against a string that reads as a number: compared as numbers.
    lite.expect("SELECT id FROM t WHERE a = '1'", "SELECT id FROM t WHERE a = 1", NUMBERS, SAME);
    lite.expect("SELECT id FROM t WHERE a + 0 = '1'", "SELECT id FROM t WHERE 1 = 0", NUMBERS, SAME);
    // A number sorts before every string.
    lite.expect("SELECT id FROM t WHERE s > 5", "SELECT id FROM t WHERE s > '5'", STRINGS, SAME);
    lite.expect("SELECT id FROM t WHERE s || '' > 5", "SELECT id FROM t", STRINGS, SAME);
    // A condition is a number, and an average is a float.
    lite.expect("SELECT SUM(a > 1) FROM t", "SELECT SUM(CASE WHEN a > 1 THEN 1 ELSE 0 END) FROM t", NUMBERS, SAME);
    lite.expect("SELECT AVG(a) FROM t", "SELECT SUM(a) / COUNT(*) FROM t", NUMBERS, DIFFER);
    lite.expect("SELECT AVG(a) FROM t", "SELECT CAST(SUM(a) AS REAL) / COUNT(*) FROM t", NUMBERS, SAME);
    // A name in double quotes that is no column is a string.
    lite.expect("SELECT id FROM t WHERE s = \"a\"", "SELECT id FROM t WHERE s = 'a'", STRINGS, SAME);
    lite.expect("SELECT id FROM t WHERE s = \"s\"", "SELECT id FROM t", STRINGS, SAME);
    // `=` tells `a` from `A`, which `LIKE` does not, and the rows hold both.
    lite.expect("SELECT id FROM t WHERE s LIKE 'ab'", "SELECT id FROM t WHERE s = 'ab'", STRINGS, DIFFER);
    lite.expect("SELECT id FROM t WHERE s LIKE 'ab'", "SELECT id FROM t WHERE LOWER(s) = 'ab'", STRINGS, SAME);
    // A sum past 64 bits is an error, and a `+` past them a float.
    lite.expect(
        "SELECT id, a + 9223372036854775807 FROM t WHERE a = 1",
        "SELECT id, 9223372036854775808.0 FROM t WHERE a = 1",
        NUMBERS,
        SAME,
    );
}

/// A row holds, in each column, a value of the kind the column declares, or NULL: SQLite stores
/// it as that kind, and a counterexample is such a database. A table with a column of no kind is
/// not loaded.
#[test]
fn the_rows_are_of_the_kinds_their_columns_declare() {
    let lite = Lite::open();
    for (column, class) in
        [("a", "integer"), ("b", "integer"), ("f", "real"), ("s", "text"), ("v", "text"), ("d", "text"), ("ts", "text")]
    {
        lite.expect(
            &format!("SELECT {column} FROM t WHERE typeof({column}) IN ('{class}', 'null')"),
            &format!("SELECT {column} FROM t"),
            MIXED,
            SAME,
        );
        // And each column does hold a value, and a NULL.
        lite.expect(&format!("SELECT {column} FROM t WHERE {column} IS NULL"), &format!("SELECT {column} FROM t"), MIXED, DIFFER);
        lite.expect(&format!("SELECT {column} FROM t WHERE {column} IS NOT NULL"), &format!("SELECT {column} FROM t"), MIXED, DIFFER);
    }
    // A `VARCHAR(3)` holds a string of any length, as SQLite lets it.
    lite.expect("SELECT v FROM t WHERE v = 'abcdef'", "SELECT v FROM t WHERE 1 = 0", MIXED, DIFFER);
    // A date column holds strings that are dates, with and without a time.
    lite.expect("SELECT d FROM t WHERE date(d) IS NOT NULL", "SELECT d FROM t WHERE d IS NOT NULL", MIXED, SAME);
    lite.expect("SELECT d FROM t WHERE length(d) = 10", "SELECT d FROM t WHERE d IS NOT NULL", MIXED, DIFFER);
    // The pair's own strings are among them, where SQLite stores them as strings: `'2020'` in a
    // date column would be the number.
    lite.expect("SELECT d FROM t WHERE d = '1999-07-04'", "SELECT d FROM t WHERE 1 = 0", MIXED, DIFFER);
    lite.expect("SELECT d FROM t WHERE d = '2020'", "SELECT d FROM t WHERE 1 = 0", MIXED, SAME);
    // A year that a part of a date is held against is the year of some dates, in a column of
    // dates and in one of strings; so is a month.
    let none = "SELECT a FROM t WHERE 1 = 0";
    lite.expect("SELECT a FROM t WHERE strftime('%Y', d) = '1987'", none, MIXED, DIFFER);
    lite.expect("SELECT a FROM t WHERE CAST(strftime('%Y', ts) AS INTEGER) = 1987", none, MIXED, DIFFER);
    lite.expect("SELECT a FROM t WHERE substr(s, 1, 4) = '1987' AND length(s) = 10", none, MIXED, DIFFER);
    lite.expect("SELECT a FROM t WHERE d LIKE '1987-03%' AND date(d) IS NOT NULL", none, MIXED, DIFFER);
    lite.expect("SELECT a FROM t WHERE strftime('%Y', d) = '1987' AND strftime('%Y', d) <> '1987'", none, MIXED, SAME);
    // The instance is written with SQLite's literals.
    let ce = lite.witness("SELECT s FROM t WHERE s = 'it''s'", "SELECT s FROM t WHERE 1 = 0", MIXED);
    assert!(ce.starts_with("t=[(") && ce.contains("'it''s'"), "{ce}");

    for (declared, why) in [
        ("NUMERIC", "typed rows"),
        ("DECIMAL(10, 2)", "typed rows"),
        ("BOOLEAN", "typed rows"),
        ("BLOB", "typed rows"),
        ("", "typed rows"),
        ("JSON", "typed rows"),
    ] {
        let ddl = format!("CREATE TABLE t (id INTEGER PRIMARY KEY, x {declared})");
        lite.refused("SELECT id FROM t", "SELECT id FROM t", &ddl, &format!("NOT-COMPARABLE:{why}"));
    }
    // SQLite's own rule for a type's name, in its order: `INT` anywhere, then `CHAR`.
    lite.expect(
        "SELECT x FROM t WHERE typeof(x) = 'integer'",
        "SELECT x FROM t WHERE x IS NOT NULL",
        "CREATE TABLE t (x POINT)",
        SAME,
    );
    lite.expect(
        "SELECT x FROM t WHERE typeof(x) = 'text'",
        "SELECT x FROM t WHERE x IS NOT NULL",
        "CREATE TABLE t (x NCHAR(4))",
        SAME,
    );
    // A generated column is not a column a row is given a value for.
    lite.refused(
        "SELECT id FROM t",
        "SELECT id FROM t",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, b INTEGER GENERATED ALWAYS AS (a + 1))",
        "NOT-COMPARABLE:the column `t.b` is generated",
    );
}

/// Two results are the same where SQLite's `=` finds each row of one in the other: the integer
/// 1 is the float 1.0, a string is never a number, and a NULL is a NULL.
#[test]
fn sqlites_own_equality_decides_what_differs() {
    let lite = Lite::open();
    lite.expect("SELECT id, a FROM t", "SELECT id, a + 0.0 FROM t", NUMBERS, SAME);
    lite.expect("SELECT id, a FROM t", "SELECT id, a + 0.5 FROM t", NUMBERS, DIFFER);
    lite.expect("SELECT id, a FROM t", "SELECT id, CAST(a AS TEXT) FROM t", NUMBERS, DIFFER);
    lite.expect("SELECT id, a FROM t", "SELECT id, NULLIF(a, a) FROM t", NUMBERS, DIFFER);
    lite.expect("SELECT id, a FROM t", "SELECT id, COALESCE(a, a) FROM t", NULLABLE, SAME);
    // Rows of two widths are no one's same rows.
    lite.expect("SELECT id FROM t", "SELECT id, a FROM t", NUMBERS, DIFFER);
    // A string is compared byte for byte.
    lite.expect("SELECT id, s FROM t", "SELECT id, UPPER(s) FROM t", STRINGS, DIFFER);
    lite.expect("SELECT id, s FROM t", "SELECT id, s || '' FROM t", STRINGS, SAME);
    // The rows are compared as a bag: how many times a row is there counts.
    lite.expect("SELECT a FROM t", "SELECT DISTINCT a FROM t", NUMBERS, DIFFER);
    lite.expect("SELECT a FROM t UNION ALL SELECT a FROM t", "SELECT a FROM t", NUMBERS, DIFFER);
}

/// A float is a number: `-0.0` is `0.0`, and the last digits of a sum, which are the order's the
/// rows were read in, are no difference.
#[test]
fn a_float_is_compared_as_a_number() {
    let lite = Lite::open();
    lite.expect("SELECT id, -f FROM t", "SELECT id, 0 - f FROM t", FLOATS, SAME);
    let two = "CREATE TABLE t (a INTEGER NOT NULL, f REAL NOT NULL); CREATE TABLE u (a INTEGER NOT NULL, f REAL NOT NULL)";
    for select in ["SUM(f / 3)", "AVG(f / 7), TOTAL(f / 3)", "a, SUM(f / 3), COUNT(*)"] {
        let group = if select.starts_with("a,") { " GROUP BY a" } else { "" };
        let a = format!("SELECT {select} FROM (SELECT a, f FROM t UNION ALL SELECT a, f FROM u) x{group}");
        let b = format!("SELECT {select} FROM (SELECT a, f FROM u UNION ALL SELECT a, f FROM t) x{group}");
        lite.expect(&a, &b, two, SAME);
    }
    // Another number is a difference, and so is a number where the other side has none.
    lite.expect("SELECT id, f FROM t", "SELECT id, f + 0.001 FROM t", FLOATS, DIFFER);
    lite.expect("SELECT id, f FROM t", "SELECT id, NULLIF(f, 1) FROM t", FLOATS, DIFFER);
    // Beside a float, what is no float is compared exactly.
    lite.expect("SELECT id, f FROM t", "SELECT id + 0.0, f FROM t", FLOATS, SAME);
    lite.expect("SELECT id, f FROM t", "SELECT id + 1, f FROM t", FLOATS, DIFFER);
    // A float column holds floats that are no integers too.
    lite.expect("SELECT id, f FROM t", "SELECT id, CAST(f AS INTEGER) FROM t", FLOATS, DIFFER);
}

/// The rows are ones SQLite accepts under the DDL, read as SQLite reads it: a `PRIMARY KEY`
/// holds NULL unless it is the `rowid` or says otherwise, a `UNIQUE` column holds NULL in many
/// rows, a `CHECK` and a foreign key are enforced.
#[test]
fn the_rows_are_ones_the_ddl_allows() {
    let lite = Lite::open();
    let null_key = "SELECT a FROM t WHERE id IS NULL";
    let none = "SELECT a FROM t WHERE 1 = 0";
    // `INT PRIMARY KEY` is not the rowid, and holds NULL.
    lite.expect(null_key, none, "CREATE TABLE t (id INT PRIMARY KEY, a INTEGER)", DIFFER);
    lite.expect(null_key, none, "CREATE TABLE t (id TEXT PRIMARY KEY, a INTEGER)", DIFFER);
    lite.expect(null_key, none, "CREATE TABLE t (id INT, a INTEGER, PRIMARY KEY (id, a))", DIFFER);
    lite.expect(null_key, none, "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER)", SAME);
    lite.expect(null_key, none, "CREATE TABLE t (id INT PRIMARY KEY NOT NULL, a INTEGER)", SAME);
    lite.expect(null_key, none, "CREATE TABLE t (id INT PRIMARY KEY, a INTEGER) WITHOUT ROWID", SAME);
    // A key is a key: no two rows hold one value of it.
    for ddl in [
        "CREATE TABLE t (id INT PRIMARY KEY, a INTEGER)",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER)",
        "CREATE TABLE t (id INT UNIQUE, a INTEGER)",
        "CREATE TABLE t (id INT, a INTEGER); CREATE UNIQUE INDEX t_id ON t (id)",
    ] {
        lite.expect(
            "SELECT id FROM t WHERE id IS NOT NULL",
            "SELECT DISTINCT id FROM t WHERE id IS NOT NULL",
            ddl,
            SAME,
        );
    }
    // And NULL is in it as often as rows have it.
    lite.expect(
        "SELECT COUNT(*) FROM t WHERE id IS NULL",
        "SELECT MIN(COUNT(*), 1) FROM t WHERE id IS NULL",
        "CREATE TABLE t (id INT UNIQUE, a INTEGER)",
        DIFFER,
    );
    // A partial index, or one over an expression, is no key of the column.
    lite.expect(
        "SELECT id FROM t",
        "SELECT DISTINCT id FROM t",
        "CREATE TABLE t (id INT NOT NULL, a INTEGER); CREATE UNIQUE INDEX t_id ON t (id) WHERE a > 0",
        DIFFER,
    );
    lite.expect(
        "SELECT a FROM t WHERE a <= 0",
        none,
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER NOT NULL CHECK (a > 0))",
        SAME,
    );
    // A `CHECK` on values no small domain holds still lets rows in, and more than one value.
    lite.expect(
        "SELECT MIN(w) FROM t",
        "SELECT MAX(w) FROM t",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, w REAL CHECK (w > 500))",
        DIFFER,
    );
    lite.expect(
        "SELECT MIN(n) FROM t",
        "SELECT MAX(n) FROM t",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, n INTEGER, CHECK (n BETWEEN 1000 AND 2000))",
        DIFFER,
    );
    // Foreign keys are enforced, in whichever order the tables are declared.
    let orphans = "SELECT c.id FROM c WHERE c.p IS NOT NULL AND c.p NOT IN (SELECT id FROM p)";
    let no_child = "SELECT id FROM c WHERE 1 = 0";
    for ddl in [
        "CREATE TABLE p (id INTEGER PRIMARY KEY); CREATE TABLE c (id INTEGER PRIMARY KEY, p INTEGER REFERENCES p (id))",
        "CREATE TABLE c (id INTEGER PRIMARY KEY, p INTEGER REFERENCES p (id)); CREATE TABLE p (id INTEGER PRIMARY KEY)",
    ] {
        lite.expect(orphans, no_child, ddl, SAME);
        // And there are children.
        lite.expect("SELECT id FROM c WHERE p IS NOT NULL", no_child, ddl, DIFFER);
    }
    lite.expect(
        orphans,
        no_child,
        "CREATE TABLE p (id INTEGER PRIMARY KEY); CREATE TABLE c (id INTEGER PRIMARY KEY, p INTEGER)",
        DIFFER,
    );
    // A `FOREIGN KEY` that names no key of its parent: SQLite creates the table and, with foreign
    // keys enforced, takes no row of it. The verdict is of the other tables' rows, and says so.
    let mismatch = "CREATE TABLE p (id INTEGER PRIMARY KEY, k INTEGER); \
                    CREATE TABLE c (id INTEGER PRIMARY KEY, p INTEGER REFERENCES p (k))";
    lite.expect("SELECT id FROM c", no_child, mismatch, SAME);
    lite.expect("SELECT id FROM p", "SELECT id FROM p WHERE 1 = 0", mismatch, DIFFER);
    let caveat = lite.outcome("SELECT id FROM c", no_child, mismatch).timing.caveat();
    assert_eq!(caveat.as_deref(), Some("no generated row of c was accepted"));
    // A table dropped is not there, and one that stays is.
    lite.refused("SELECT id FROM t", "SELECT id FROM t", &format!("{NUMBERS}; DROP TABLE t"), "NO-SCHEMA");
    lite.expect(
        "SELECT id FROM t",
        "SELECT id FROM t WHERE a = a",
        &format!("CREATE TABLE gone (x INTEGER); {NUMBERS}; DROP TABLE gone"),
        SAME,
    );
}

/// Sittings of a course, each in a venue, and who is enrolled in one: a `CHECK` list and a `CHECK`
/// range on columns of a key, and two foreign keys of several columns, each column `NOT NULL`
/// as SQLite does not make a key's. A row of `sitting` is drawn now and then, since the literals
/// of a `CHECK` are among a column's values; one of `enrol`, which must name it by four columns,
/// is not.
const TERMS: &str = "\
CREATE TABLE venue (hall TEXT NOT NULL, room TEXT NOT NULL, seats INTEGER, PRIMARY KEY (hall, room));
CREATE TABLE sitting (
  course TEXT NOT NULL, part TEXT NOT NULL,
  term TEXT NOT NULL CHECK (term IN ('Fall', 'Winter', 'Spring', 'Summer')),
  yr INTEGER NOT NULL CHECK (yr > 1701 AND yr < 2100),
  hall TEXT, room TEXT,
  PRIMARY KEY (course, part, term, yr),
  FOREIGN KEY (hall, room) REFERENCES venue (hall, room)
);
CREATE TABLE enrol (
  who TEXT NOT NULL, course TEXT NOT NULL, part TEXT NOT NULL, term TEXT NOT NULL, yr INTEGER NOT NULL,
  mark TEXT,
  PRIMARY KEY (who, course, part, term, yr),
  FOREIGN KEY (course, part, term, yr) REFERENCES sitting (course, part, term, yr)
)";

/// A table whose every row a `CHECK` holds to values outside the small domains.
const GADGET: &str = "CREATE TABLE gadget (id INTEGER PRIMARY KEY, \
    state TEXT NOT NULL CHECK (state IN ('on', 'off')), level INTEGER NOT NULL CHECK (level >= 10))";

/// Issue #603. A table whose rows must name a row of another by a key of several columns was
/// empty on every trial, and the pair was compared over no rows of it. The constraint trials
/// draw a column by what its `CHECK` accepts and fill a foreign key from a row of the table it
/// references, so the table holds rows; SQLite still decides which.
#[test]
fn a_table_its_constraints_kept_empty_holds_rows() {
    let lite = Lite::open();
    let o = lite.outcome("SELECT who FROM enrol", "SELECT who FROM enrol WHERE mark IS NOT NULL", TERMS);
    assert_eq!(o.timing.constraint_trials, CFG.trials / 4);
    assert_eq!(o.timing.caveat(), None);
    match o.verdict {
        // The instance holds the rows each row names, down to the venue.
        Verdict::NotEquivalent(w) => {
            assert!(w.contains("enrol=[(") && w.contains("sitting=[(") && w.contains("venue=[("), "{w}")
        }
        v => panic!("{}", v.label()),
    }
    for (a, b, ddl, holds) in [
        ("SELECT id FROM gadget", "SELECT id FROM gadget WHERE level > 10", GADGET, ",10)"),
        ("SELECT id FROM gadget", "SELECT id FROM gadget WHERE state = 'on'", GADGET, "'off'"),
        ("SELECT who FROM enrol", "SELECT who FROM enrol WHERE yr > 1702", TERMS, ",1702,"),
        ("SELECT who FROM enrol", "SELECT who FROM enrol WHERE yr < 2099", TERMS, ",2099,"),
        // A value the pair itself names, inside the range.
        ("SELECT who FROM enrol", "SELECT who FROM enrol WHERE yr <> 2009", TERMS, ",2009,"),
        // A key that may be NULL is NULL in some rows and names a row in others.
        ("SELECT course FROM sitting", "SELECT course FROM sitting WHERE hall IS NULL", TERMS, "sitting=[("),
        ("SELECT course FROM sitting", "SELECT course FROM sitting WHERE hall IS NOT NULL", TERMS, "NULL"),
    ] {
        let w = lite.witness(a, b, ddl);
        assert!(w.contains(holds), "{w}\n  A: {a}\n  B: {b}");
    }
    // What the constraints make equivalent is not refuted, and now on tables that hold rows, so
    // nothing is said of an empty one.
    for (a, b, ddl) in [
        (
            "SELECT who FROM enrol",
            "SELECT e.who FROM enrol e JOIN sitting s \
             ON e.course = s.course AND e.part = s.part AND e.term = s.term AND e.yr = s.yr",
            TERMS,
        ),
        (
            "SELECT s.course FROM sitting s JOIN venue v ON s.hall = v.hall AND s.room = v.room",
            "SELECT course FROM sitting WHERE hall IS NOT NULL AND room IS NOT NULL",
            TERMS,
        ),
        (
            "SELECT course FROM sitting",
            "SELECT course FROM sitting WHERE term IN ('Fall', 'Winter', 'Spring', 'Summer')",
            TERMS,
        ),
        ("SELECT course FROM sitting", "SELECT course FROM sitting WHERE yr >= 1702 AND yr <= 2099", TERMS),
        ("SELECT id FROM gadget", "SELECT id FROM gadget WHERE state = 'on' OR state = 'off'", GADGET),
        ("SELECT id FROM gadget", "SELECT id FROM gadget WHERE level > 9", GADGET),
        ("SELECT id FROM gadget", "SELECT DISTINCT id FROM gadget", GADGET),
        ("SELECT hall, room FROM venue", "SELECT DISTINCT hall, room FROM venue", TERMS),
    ] {
        let o = lite.outcome(a, b, ddl);
        assert_eq!(o.verdict.label(), SAME, "\n  A: {a}\n  B: {b}");
        assert_eq!(o.timing.caveat(), None, "\n  A: {a}\n  B: {b}");
        assert_eq!(o.timing.constraint_trials, CFG.trials / 4, "\n  A: {a}\n  B: {b}");
    }
    // A schema with no `CHECK` to draw by and no foreign key is given none of these trials, so
    // its pair runs the trials it ran.
    for ddl in [NUMBERS, "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, b INTEGER, CHECK (a <= b))"] {
        let o = lite.outcome("SELECT id FROM t", "SELECT id FROM t WHERE 1 = 1", ddl);
        assert_eq!(o.verdict.label(), SAME, "{ddl}");
        assert_eq!(o.timing.constraint_trials, 0, "{ddl}");
    }
    // A foreign key alone is reason for them, and a `CHECK` that holds a column alone.
    for ddl in [
        "CREATE TABLE p (id INTEGER PRIMARY KEY); CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p (id))",
        "CREATE TABLE p (id INTEGER PRIMARY KEY); CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER REFERENCES p)",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER CHECK (a < 0))",
    ] {
        let o = lite.outcome("SELECT id FROM t", "SELECT id FROM t WHERE 1 = 1", ddl);
        assert_eq!(o.verdict.label(), SAME, "{ddl}");
        assert_eq!(o.timing.constraint_trials, CFG.trials / 4, "{ddl}");
    }
}

/// SQLite gives no way to hold the clock, so a side that reads it is not compared, however it
/// spells the reading; nor is one that reads the machine's time zone. A date function of a
/// column and of strings is run.
#[test]
fn the_clock_is_not_read() {
    let lite = Lite::open();
    let plain = "SELECT id FROM t";
    for a in [
        "SELECT id, date('now') FROM t",
        "SELECT id, DATE('NOW') FROM t",
        "SELECT id, date(\"now\") FROM t",
        "SELECT id, datetime() FROM t",
        "SELECT id, strftime('%Y') FROM t",
        "SELECT id, julianday('now') - julianday(d) FROM t",
        "SELECT id, CURRENT_DATE FROM t",
        "SELECT id FROM t WHERE ts < CURRENT_TIMESTAMP",
        "SELECT id, current_time FROM t",
        // In the place of the time value, `subsec` is now.
        "SELECT id, unixepoch('subsec') FROM t",
        "SELECT id, strftime('%Y', 'SUBSECOND') FROM t",
        "SELECT id, timediff(d, 'subsec') FROM t",
        // Spelled so that no reading of the text finds it: the function itself refuses.
        "SELECT id, date('n' || 'ow') FROM t",
        "SELECT id, date('sub' || 'sec') FROM t",
        "SELECT id, date('now' || char(0) || 'x') FROM t",
        "SELECT id, strftime('%Y', lower('NOW')) FROM t",
        "SELECT id, unixepoch(d, 'start of day', replace('xnow', 'x', '')) FROM t WHERE 1 = 0 OR d IS NULL OR 1",
    ] {
        lite.refused(a, plain, DATES, "NOT-COMPARABLE:clock");
    }
    for a in [
        "SELECT id, datetime(ts, 'localtime') FROM t",
        "SELECT id, datetime(ts, 'utc') FROM t",
    ] {
        lite.refused(a, plain, DATES, "NOT-COMPARABLE:session");
    }
    lite.refused("SELECT id, datetime(ts, 'local' || 'time') FROM t", plain, DATES, "NOT-COMPARABLE:clock");
    // A date function is otherwise SQLite's own.
    lite.expect("SELECT id, strftime('%Y', d) FROM t", "SELECT id, substr(d, 1, 4) FROM t", DATES, SAME);
    lite.expect("SELECT id, strftime('%Y', d) FROM t", "SELECT id, substr(d, 1, 3) FROM t", DATES, DIFFER);
    lite.expect("SELECT id, date(d, '+1 day', '-1 day') FROM t", "SELECT id, date(d) FROM t", DATES, SAME);
    lite.expect("SELECT id, date(d, '+1 day') FROM t", "SELECT id, date(d) FROM t", DATES, DIFFER);
    // After the time value `subsec` is a modifier, which reads nothing.
    lite.expect("SELECT id, time(ts, 'subsec') FROM t", "SELECT id, strftime('%H:%M:%f', ts) FROM t", DATES, SAME);
    lite.expect(
        "SELECT id, julianday(ts) - julianday(d) FROM t",
        "SELECT id, julianday(ts) - julianday(d, '+0 days') FROM t",
        DATES,
        SAME,
    );
    lite.expect("SELECT id FROM t WHERE d < '2020-01-02'", "SELECT id FROM t WHERE date(d) < '2020-01-02'", DATES, SAME);
}

/// Only a `SELECT` over the pair's own tables is run, and only a DDL of tables and indexes. What
/// the text does not show, SQLite's authorizer is asked.
#[test]
fn only_a_select_over_the_pairs_own_tables_is_run() {
    let lite = Lite::open();
    let plain = "SELECT a FROM t";
    for (a, why) in [
        ("DELETE FROM t", "NOT-COMPARABLE:not a query"),
        ("INSERT INTO t VALUES (9, 9) RETURNING a", "NOT-COMPARABLE:not a query"),
        ("WITH q AS (SELECT 1) DELETE FROM t", "NOT-COMPARABLE"),
        ("EXPLAIN SELECT a FROM t", "NOT-COMPARABLE:explain"),
        ("EXPLAIN QUERY PLAN SELECT a FROM t", "NOT-COMPARABLE:explain"),
        ("PRAGMA table_info(t)", "NOT-COMPARABLE"),
        ("SELECT a FROM t; SELECT a FROM t", "NOT-COMPARABLE:a side is 2 statements"),
        ("SELECT a FROM t WHERE a = ?", "NOT-COMPARABLE:parameters"),
        ("SELECT a FROM t WHERE a = ?1", "NOT-COMPARABLE:parameters"),
        ("SELECT a FROM t WHERE a = :a", "NOT-COMPARABLE:parameters"),
        ("SELECT a FROM t WHERE a = @a", "NOT-COMPARABLE:parameters"),
        ("SELECT a FROM t WHERE a = $a", "NOT-COMPARABLE:parameters"),
        ("SELECT a COLLATE NOCASE FROM t", "NOT-COMPARABLE:collation"),
        ("SELECT a FROM t ORDER BY a COLLATE RTRIM", "NOT-COMPARABLE:collation"),
        ("SELECT a FROM main.t", "NOT-COMPARABLE:a table named with its database"),
        ("SELECT name FROM sqlite_master", "NOT-COMPARABLE:the table `sqlite_master`"),
        ("SELECT name FROM sqlite_schema", "NOT-COMPARABLE:the table"),
        ("SELECT a FROM t WHERE EXISTS (SELECT 1 FROM sqlite_temp_master)", "NOT-COMPARABLE:the table"),
        ("SELECT name FROM pragma_table_info('t')", "NOT-COMPARABLE:a table that is a function's result"),
        ("SELECT value FROM json_each('[1]')", "NOT-COMPARABLE:a table that is a function's result"),
        ("SELECT rowid FROM t", "NOT-COMPARABLE:the `rowid`"),
        ("SELECT a FROM t ORDER BY _rowid_", "NOT-COMPARABLE:the `_rowid_`"),
        ("SELECT t.\"oid\" FROM t", "NOT-COMPARABLE:the `oid`"),
        ("SELECT a, random() FROM t", "NONDET-SKIP"),
        ("SELECT a FROM t ORDER BY RANDOM()", "NONDET-SKIP"),
        ("SELECT a, randomblob(4) FROM t", "NONDET-SKIP"),
        ("SELECT a, sqlite_version() FROM t", "NOT-COMPARABLE:session"),
        ("SELECT a, last_insert_rowid() FROM t", "NOT-COMPARABLE:session"),
        ("SELECT a, changes() FROM t", "NOT-COMPARABLE:session"),
        ("SELECT a, load_extension('x') FROM t", "NOT-COMPARABLE:session"),
        ("SELECT a, json_extract('{}', '$.a') FROM t", "NOT-COMPARABLE:the function `json_extract`"),
        ("SELECT a, no_such_function(a) FROM t", "ERROR:no such function"),
    ] {
        lite.refused(a, plain, NUMBERS, why);
        lite.refused(plain, a, NUMBERS, why);
    }
    // A table that declares a column called `rowid` has one.
    lite.expect(
        "SELECT rowid FROM t",
        "SELECT t.rowid FROM t",
        "CREATE TABLE t (rowid INTEGER NOT NULL, a INTEGER)",
        SAME,
    );
    for (ddl, why) in [
        ("CREATE VIEW v AS SELECT 1 AS a", "NOT-COMPARABLE:ddl"),
        ("CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER); CREATE TRIGGER g AFTER INSERT ON t BEGIN DELETE FROM t; END", "NOT-COMPARABLE:ddl"),
        ("CREATE VIRTUAL TABLE t USING fts5 (a)", "NOT-COMPARABLE:ddl"),
        ("CREATE TEMP TABLE t (id INTEGER PRIMARY KEY, a INTEGER)", "NOT-COMPARABLE:ddl"),
        ("CREATE TABLE t AS SELECT 1 AS a", "NOT-COMPARABLE:ddl: CREATE TABLE … AS SELECT"),
        ("CREATE TABLE main.t (id INTEGER PRIMARY KEY, a INTEGER)", "NOT-COMPARABLE:ddl: a name with a `.`"),
        ("CREATE TABLE t (id INTEGER PRIMARY KEY, a TEXT COLLATE NOCASE)", "NOT-COMPARABLE:ddl: collation"),
        ("ATTACH DATABASE ':memory:' AS other; CREATE TABLE t (a INTEGER)", "NOT-COMPARABLE:ddl"),
        ("PRAGMA foreign_keys = OFF; CREATE TABLE t (a INTEGER)", "NOT-COMPARABLE:ddl"),
        ("CREATE TABLE t (a INTEGER); INSERT INTO t VALUES (1)", "NOT-COMPARABLE:ddl"),
        ("CREATE TABLE t (a INTEGER); ALTER TABLE t ADD COLUMN b INTEGER", "NOT-COMPARABLE:ddl"),
        ("CREATE TABLE t (a INTEGER DEFAULT (random()))", "NONDET-SKIP"),
        ("CREATE TABLE t (a INTEGER CHECK (a > sqlite_version()))", "NOT-COMPARABLE:session"),
        ("CREATE TABLE t (a INTEGER); CREATE INDEX i ON t (json_extract(a, '$'))", "NOT-COMPARABLE:the function"),
        ("", "NO-SCHEMA"),
        ("CREATE TABLE u (a INTEGER)", "NO-TABLES"),
    ] {
        lite.refused(plain, plain, ddl, why);
    }
    // A `CHECK` that reads the clock is not run either.
    lite.refused(
        plain,
        plain,
        "CREATE TABLE t (a INTEGER, d DATE CHECK (d < date('now')))",
        "NOT-COMPARABLE:clock",
    );
}

/// A side is the one statement SQLite reads it as, with or without the `;` it ends with.
#[test]
fn a_side_is_one_statement_however_it_ends() {
    let lite = Lite::open();
    for a in [
        "SELECT a FROM t;",
        "SELECT a FROM t ; ",
        "SELECT a FROM t -- the end",
        "SELECT a FROM t; -- the end",
        "SELECT a FROM t /* the end */ ;",
        "  \n SELECT a\nFROM t\n",
        "SELECT a FROM [t]",
        "SELECT `a` FROM \"t\"",
        "SELECT a FROM t WHERE ';' <> 'x;'",
    ] {
        lite.expect(a, "SELECT a FROM t", NUMBERS, SAME);
    }
    lite.refused("SELECT a FROM t WHERE a = 'unterminated", "SELECT a FROM t", NUMBERS, "NOT-COMPARABLE:lex");
    lite.refused("SELECT a FROM", "SELECT a FROM t", NUMBERS, "NOT-COMPARABLE:parse");
    // What sqlparser reads and SQLite does not is SQLite's to refuse.
    lite.refused("SELECT a FROM t WHERE a = ANY (SELECT a FROM t)", "SELECT a FROM t", NUMBERS, "ERROR:");
    lite.refused("SELECT nope FROM t", "SELECT a FROM t", NUMBERS, "ERROR:no such column");
}

/// A row SQLite picks among several is no difference: a column outside the `GROUP BY`, the first
/// row of a subquery used as a value, the order `GROUP_CONCAT` met its values in, the rows a
/// `LIMIT` keeps. Where the rows settle the choice, the values are compared.
#[test]
fn a_choice_among_rows_is_no_difference() {
    let lite = Lite::open();
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER NOT NULL, s TEXT NOT NULL); \
               CREATE TABLE u (id INTEGER PRIMARY KEY, a INTEGER NOT NULL, s TEXT NOT NULL)";
    for (a, b, want) in [
        // A column outside the `GROUP BY`: some row's. How many groups there are is compared.
        ("SELECT a, s FROM t GROUP BY a", "SELECT a, MIN(s) FROM t GROUP BY a", SAME),
        ("SELECT a, s FROM t GROUP BY a", "SELECT a, MAX(s) FROM t GROUP BY a", SAME),
        ("SELECT a, s FROM t GROUP BY a", "SELECT a, s FROM t", DIFFER),
        ("SELECT s FROM t GROUP BY a ORDER BY s", "SELECT MIN(s) FROM t GROUP BY a ORDER BY 1", SAME),
        // One that decides which rows there are: nothing is compared.
        ("SELECT a FROM t GROUP BY a HAVING s = 'a'", "SELECT a FROM t GROUP BY a HAVING MIN(s) = 'a'", "NONDET-SKIP"),
        ("SELECT DISTINCT s FROM (SELECT a, s FROM t GROUP BY a) x", "SELECT DISTINCT s FROM t", "NONDET-SKIP"),
        ("SELECT DISTINCT a, s FROM t GROUP BY a", "SELECT a, MIN(s) FROM t GROUP BY a", "NONDET-SKIP"),
        // The rows of a group agree on it: the values are compared.
        ("SELECT id, s FROM t GROUP BY id", "SELECT id, s FROM t", SAME),
        ("SELECT id, s FROM t GROUP BY id", "SELECT id, s || 'x' FROM t", DIFFER),
        ("SELECT t.id, t.s, COUNT(*) FROM t JOIN u ON u.a = t.id GROUP BY u.a", "SELECT t.id, t.s || '', COUNT(*) FROM t JOIN u ON u.a = t.id GROUP BY t.id", SAME),
        ("SELECT a, s FROM t WHERE s = 'a' GROUP BY a", "SELECT DISTINCT a, 'a' FROM t WHERE s = 'a'", SAME),
        ("SELECT a, s FROM t WHERE s = 'a' GROUP BY a", "SELECT DISTINCT a, 'b' FROM t WHERE s = 'a'", DIFFER),
        ("SELECT a AS k, a + 1 FROM t GROUP BY k", "SELECT DISTINCT a, a + 1 FROM t", SAME),
        ("SELECT a, a + 1 FROM t GROUP BY 1", "SELECT DISTINCT a, a + 2 FROM t", DIFFER),
        // Beside one `MAX`, the row that holds it: one row where its argument is a key.
        ("SELECT s, MAX(id) FROM t", "SELECT (SELECT s FROM t ORDER BY id DESC LIMIT 1), MAX(id) FROM t", SAME),
        ("SELECT s, MAX(id) FROM t", "SELECT (SELECT s FROM t ORDER BY id LIMIT 1), MAX(id) FROM t", DIFFER),
        ("SELECT s, MIN(id) FROM t", "SELECT (SELECT s FROM t ORDER BY id LIMIT 1), MIN(id) FROM t", SAME),
        // Several rows where it is not, and with two of them, a row of either.
        ("SELECT s, MAX(a) FROM t", "SELECT (SELECT MIN(s) FROM t WHERE a = (SELECT MAX(a) FROM t)), MAX(a) FROM t", SAME),
        ("SELECT id, MAX(a), MIN(a) FROM t", "SELECT MIN(id), MAX(a), MIN(a) FROM t", SAME),
        // A subquery used as a value returns its first row.
        ("SELECT id, (SELECT s FROM u) FROM t", "SELECT id, (SELECT MIN(s) FROM u) FROM t", "NONDET-SKIP"),
        ("SELECT id FROM t WHERE s = (SELECT s FROM u)", "SELECT id FROM t WHERE s = (SELECT MIN(s) FROM u)", "NONDET-SKIP"),
        ("SELECT id FROM t WHERE s = (SELECT s FROM u ORDER BY a)", "SELECT id FROM t WHERE s = (SELECT MIN(s) FROM u)", "NONDET-SKIP"),
        ("SELECT id FROM t WHERE s = (SELECT s FROM u ORDER BY id)", "SELECT id FROM t WHERE s = (SELECT u.s FROM u ORDER BY u.id ASC LIMIT 1)", SAME),
        ("SELECT id FROM t WHERE s = (SELECT s FROM u ORDER BY id)", "SELECT id FROM t WHERE s = (SELECT s FROM u ORDER BY id DESC)", DIFFER),
        // One row where a key is held to a value, and the values are compared.
        ("SELECT id, (SELECT s FROM u WHERE u.id = t.a) FROM t", "SELECT t.id, u.s FROM t LEFT JOIN u ON u.id = t.a", SAME),
        ("SELECT id, (SELECT s FROM u WHERE u.id = t.a) FROM t", "SELECT t.id, u.s || 'x' FROM t LEFT JOIN u ON u.id = t.a", DIFFER),
        ("SELECT id FROM t WHERE s = (SELECT s FROM u WHERE u.id = 1)", "SELECT t.id FROM t JOIN u ON u.id = 1 AND u.s = t.s", SAME),
        ("SELECT id FROM t WHERE a > (SELECT AVG(a) FROM u)", "SELECT id FROM t WHERE a > (SELECT AVG(a) FROM u WHERE 1)", SAME),
        // `GROUP_CONCAT` joins in the order it met the rows.
        ("SELECT GROUP_CONCAT(s) FROM t", "SELECT GROUP_CONCAT(s) FROM (SELECT s FROM t ORDER BY s DESC) x", SAME),
        ("SELECT a FROM t GROUP BY a HAVING GROUP_CONCAT(s) = 'a,b'", "SELECT a FROM t GROUP BY a HAVING MIN(s) = 'a'", "NONDET-SKIP"),
        ("SELECT COUNT(*), GROUP_CONCAT('x') FROM t", "SELECT COUNT(*), GROUP_CONCAT('x', ',') FROM t", SAME),
        // The rows a `LIMIT` keeps among those that tie are SQLite's choice, and SQLite takes the
        // first it stored: on an instance where rows tie across the cut, no more is compared
        // than how many rows there are.
        ("SELECT id FROM t ORDER BY a LIMIT 1", "SELECT id FROM t ORDER BY a, id LIMIT 1", SAME),
        ("SELECT id FROM t ORDER BY a LIMIT 1", "SELECT id FROM t ORDER BY a, id DESC LIMIT 1", SAME),
        ("SELECT id, s FROM t ORDER BY a LIMIT 2", "SELECT id, s FROM t ORDER BY a, s DESC, id DESC LIMIT 2", SAME),
        ("SELECT s FROM t ORDER BY a DESC LIMIT 1", "SELECT MAX(s) FROM t WHERE a = (SELECT MAX(a) FROM t) HAVING COUNT(*) > 0", SAME),
        ("SELECT a, COUNT(*) FROM t GROUP BY a ORDER BY COUNT(*) DESC LIMIT 1", "SELECT a, COUNT(*) FROM t GROUP BY a ORDER BY COUNT(*) DESC, a DESC LIMIT 1", SAME),
        ("SELECT id FROM t LIMIT 1", "SELECT MAX(id) FROM t HAVING COUNT(*) > 0", SAME),
        ("SELECT id FROM t ORDER BY a LIMIT 1", "SELECT id FROM t ORDER BY a", DIFFER),
        ("SELECT id FROM t ORDER BY id LIMIT 2", "SELECT id FROM t ORDER BY id DESC LIMIT 2", DIFFER),
        // And on an instance where none do, the rows are the query's own, and are compared.
        ("SELECT id FROM t ORDER BY a LIMIT 1", "SELECT id FROM t ORDER BY a DESC LIMIT 1", DIFFER),
        ("SELECT s FROM t ORDER BY a DESC LIMIT 1", "SELECT MIN(s) FROM t HAVING COUNT(*) > 0", DIFFER),
        ("SELECT a, COUNT(*) FROM t GROUP BY a ORDER BY COUNT(*) DESC LIMIT 1", "SELECT a, COUNT(*) FROM t GROUP BY a ORDER BY COUNT(*) LIMIT 1", DIFFER),
        ("SELECT id FROM t LIMIT 1", "SELECT id + 1 FROM t LIMIT 1", DIFFER),
        ("SELECT t.id FROM t JOIN u ON u.a = t.a ORDER BY u.s LIMIT 1", "SELECT t.id FROM t JOIN u ON u.a = t.a ORDER BY u.s DESC LIMIT 1", DIFFER),
        // That is asked of a side's own `LIMIT`, with no `OFFSET`, and under `DISTINCT` only of
        // keys the side returns. Any other still compares how many rows there are.
        ("SELECT id FROM t ORDER BY a LIMIT 1 OFFSET 1", "SELECT id FROM t ORDER BY a DESC LIMIT 1 OFFSET 1", SAME),
        ("SELECT DISTINCT s FROM t ORDER BY a LIMIT 1", "SELECT DISTINCT s FROM t ORDER BY a DESC LIMIT 1", SAME),
        ("SELECT id FROM (SELECT id, a FROM t ORDER BY a LIMIT 2) x", "SELECT id FROM (SELECT id, a FROM t ORDER BY a DESC LIMIT 2) x", SAME),
        ("SELECT id FROM t ORDER BY a LIMIT 1 OFFSET 1", "SELECT id FROM t ORDER BY a LIMIT 2 OFFSET 1", DIFFER),
        // Rows of two widths are two results, whichever rows SQLite chose.
        ("SELECT id FROM t ORDER BY a LIMIT 1 OFFSET 1", "SELECT id, a FROM t ORDER BY a LIMIT 1 OFFSET 1", DIFFER),
        ("SELECT a FROM t WHERE id IN (SELECT id FROM u LIMIT 1)", "SELECT a FROM t WHERE id IN (SELECT MIN(id) FROM u)", "NONDET-SKIP"),
    ] {
        lite.expect(a, b, ddl, want);
    }
}

/// Two queries that return the same rows as two lists are told apart, with the instance, by the
/// columns the caller says each sorts by. Rows that tie on every key are no difference.
#[test]
fn the_same_rows_in_another_order_are_a_counterexample_of_their_own() {
    let lite = Lite::open();
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER NOT NULL, b INTEGER, f REAL NOT NULL)";
    let first: Option<&[usize]> = Some(&[0]);
    let order = "NOT-EQUIVALENT-ORDER";
    lite.expect_sorted("SELECT a, id FROM t ORDER BY a", "SELECT a, id FROM t ORDER BY a DESC", ddl, [first, first], 2, order);
    lite.expect_sorted("SELECT a, id FROM t ORDER BY a", "SELECT a, id FROM t ORDER BY a, id DESC", ddl, [first, Some(&[0, 1])], 2, order);
    lite.expect_sorted("SELECT a, id FROM t ORDER BY a", "SELECT a, id FROM t", ddl, [first, None], 2, order);
    // Ties are no difference, nor is an order spelled another way.
    lite.expect_sorted("SELECT a, id FROM t ORDER BY a", "SELECT a, id FROM t ORDER BY a, id DESC", ddl, [first, first], 2, SAME);
    lite.expect_sorted("SELECT a, id FROM t ORDER BY a", "SELECT a, id FROM t ORDER BY a + 0", ddl, [first, first], 2, SAME);
    // A NULL sorts first, as SQLite sorts it.
    lite.expect_sorted("SELECT b, id FROM t ORDER BY b", "SELECT b, id FROM t ORDER BY b NULLS FIRST", ddl, [first, first], 2, SAME);
    lite.expect_sorted("SELECT b, id FROM t ORDER BY b", "SELECT b, id FROM t ORDER BY b NULLS LAST", ddl, [first, first], 2, order);
    // A float key is a number, and what follows it is not read.
    lite.expect_sorted("SELECT f, id FROM t ORDER BY f", "SELECT f + 0, id FROM t ORDER BY 1", ddl, [first, first], 2, SAME);
    lite.expect_sorted("SELECT f, id FROM t ORDER BY f", "SELECT f, id FROM t ORDER BY f DESC", ddl, [first, first], 2, order);
    // Two results that differ are that, whatever their order.
    lite.expect_sorted("SELECT a, id FROM t ORDER BY a", "SELECT a + 1, id FROM t ORDER BY a DESC", ddl, [first, first], 2, DIFFER);
    // And with no columns given, the lists are bags.
    lite.expect("SELECT a, id FROM t ORDER BY a", "SELECT a, id FROM t ORDER BY a DESC", ddl, SAME);
}

/// What SQLite rejects of a side is an error, and what it raises on some rows and not on others
/// is said with the trials that ran.
#[test]
fn what_sqlite_rejects_is_an_error() {
    let lite = Lite::open();
    lite.refused("SELECT a FROM t GROUP BY", "SELECT a FROM t", NUMBERS, "NOT-COMPARABLE:parse");
    lite.refused("SELECT a, b FROM t", "SELECT a FROM t", NUMBERS, "ERROR:no such column: b");
    lite.refused("SELECT a FROM t UNION SELECT a, id FROM t", "SELECT a FROM t", NUMBERS, "ERROR:");
    // Whichever side it is, that is SQLite's refusal of the query (#472).
    let (refused, taken) = ("SELECT nope FROM t", "SELECT a FROM t");
    for (a, b) in [(refused, taken), (taken, refused)] {
        assert!(lite.outcome(a, b, NUMBERS).timing.engine_refused, "A: {a}\n  B: {b}");
    }
    // An error SQLite raises only when it runs the query is not.
    let raised = lite.outcome("SELECT a FROM t LIMIT 'x'", taken, NUMBERS);
    assert_eq!(raised.verdict.label(), "ERROR:datatype mismatch");
    assert!(!raised.timing.engine_refused);
    // Nor is the error of a function that this build lacks and another SQLite may have.
    let missing = lite.outcome("SELECT a FROM t WHERE a REGEXP '^1'", taken, NUMBERS);
    assert!(missing.verdict.label().starts_with("ERROR:no such function: "), "{}", missing.verdict.label());
    assert!(!missing.timing.engine_refused);
    // A wrong call of a function it has is a refusal.
    assert!(lite.outcome("SELECT abs(a, 1) FROM t", taken, NUMBERS).timing.engine_refused);
    // A sum past 64 bits raises an error, on the rows that reach it and on no others: the
    // trials that ran without one are the pair's, and the verdict says there were others.
    let o = lite.outcome("SELECT SUM(a) FROM t", "SELECT SUM(a + 0) FROM t", NUMBERS);
    assert_eq!(o.verdict.label(), SAME);
    let (ok, why) = o.verdict.partial().expect("some trials raise");
    // The sum is added up in the order of the rows, so whether it passes 64 bits on the way is
    // that order's too.
    assert!(ok > 0 && (why.contains("integer overflow") || why.contains("another order")), "{ok} {why}");
    let o = lite.outcome("SELECT a + 9223372036854775807 FROM t WHERE a < 0", "SELECT a FROM t WHERE 1 = 0", NUMBERS);
    assert_eq!(o.verdict.label(), DIFFER, "{:?}", o.verdict.partial());
}

/// SQLite's mathematical functions are this build's, as they are the SQLite shell's, and a side
/// may call them (#600): a pair that does is run, and is not an error of a function that is
/// missing.
#[test]
fn the_mathematical_functions_are_called() {
    let lite = Lite::open();
    // The pair of #600: a float with a fraction tells the two apart.
    lite.expect("SELECT id, CEIL(f) FROM t", "SELECT id, FLOOR(f) FROM t", FLOATS, DIFFER);
    lite.expect("SELECT id, CEIL(f) FROM t", "SELECT id, -FLOOR(-f) FROM t", FLOATS, SAME);
    // Of an integer each is that integer, where PostgreSQL's is a float: the quotient is the
    // integers'.
    lite.expect("SELECT id, CEIL(a) / 2 FROM t", "SELECT id, a / 2 FROM t", NUMBERS, SAME);
    lite.expect("SELECT id, CEIL(a) / 2 FROM t", "SELECT id, CAST(a AS REAL) / 2 FROM t", NUMBERS, DIFFER);
    // A negative number has no root, which is NULL to SQLite and no error.
    let floats = "CREATE TABLE t (id INTEGER PRIMARY KEY, f REAL)";
    lite.expect("SELECT id FROM t WHERE SQRT(f) IS NULL", "SELECT id FROM t WHERE f IS NULL OR f < 0", floats, SAME);
    lite.expect("SELECT id FROM t WHERE SQRT(f) IS NULL", "SELECT id FROM t WHERE f IS NULL", floats, DIFFER);
    // Each of them, by the name a query writes: the rows are compared, whatever they hold.
    for name in lite::MATH_FUNCS {
        let call = match *name {
            "pi" => "PI()".to_string(),
            "atan2" | "mod" | "pow" | "power" => format!("{}(f, 2)", name.to_uppercase()),
            _ => format!("{}(f)", name.to_uppercase()),
        };
        lite.expect(&format!("SELECT id, {call} FROM t"), &format!("SELECT {call}, id FROM t"), floats, DIFFER);
        lite.expect(&format!("SELECT id, {call} FROM t"), &format!("SELECT id, {call} + 0 FROM t"), floats, SAME);
    }
}

/// The keywords of the SQLite this build compiles, by its own count and its own names.
fn keywords_of_sqlite() -> Vec<String> {
    use rusqlite::ffi;
    let mut found = Vec::new();
    // SAFETY: the two functions read a table that is part of the library's code and take no
    // connection. `sqlite3_keyword_name` writes a pointer into that table and the length of the
    // name there, for an index below `sqlite3_keyword_count`, and the bytes are copied out
    // before either is used again.
    unsafe {
        for i in 0..ffi::sqlite3_keyword_count() {
            let mut text: *const std::ffi::c_char = std::ptr::null();
            let mut len: std::ffi::c_int = 0;
            assert_eq!(ffi::sqlite3_keyword_name(i, &mut text, &mut len), ffi::SQLITE_OK, "keyword {i}");
            assert!(!text.is_null() && len > 0, "keyword {i}");
            let bytes = std::slice::from_raw_parts(text.cast::<u8>(), len as usize);
            found.push(String::from_utf8(bytes.to_vec()).expect("a keyword is ASCII"));
        }
    }
    found
}

/// What the frontend's SQLite dialect (`src/sqlite.rs`) takes SQLite to do, asked of SQLite: the
/// reader refuses or rewrites on these grounds, and a SQLite that behaved otherwise would make
/// its list wrong.
#[test]
fn sqlite_does_what_the_frontends_dialect_takes_it_to_do() {
    // The words a name is refused for outside quotes are this SQLite's keywords, all of them.
    let mut keywords = keywords_of_sqlite();
    keywords.sort();
    assert_eq!(keywords, sqleq::sqlite::KEYWORDS, "the keywords of SQLite {}", lite::VERSION);

    let lite = Lite::open();
    // A primary key holds NULL, unless it is the row id: one column declared INTEGER, and no
    // more than that word. `INTEGER PRIMARY KEY DESC` on the column is not the row id, and the
    // same key written after the columns is.
    let null_key = ["SELECT n FROM t WHERE id IS NULL", "SELECT n FROM t WHERE 1 = 0"];
    for (ddl, want) in [
        ("CREATE TABLE t (id INTEGER PRIMARY KEY, n INTEGER)", SAME),
        ("CREATE TABLE t (id INTEGER, n INTEGER, PRIMARY KEY (id))", SAME),
        ("CREATE TABLE t (id INTEGER, n INTEGER, PRIMARY KEY (id DESC))", SAME),
        ("CREATE TABLE t (id INTEGER PRIMARY KEY DESC, n INTEGER)", DIFFER),
        ("CREATE TABLE t (id INTEGER(10) PRIMARY KEY, n INTEGER)", DIFFER),
        ("CREATE TABLE t (id INT PRIMARY KEY, n INTEGER)", DIFFER),
        ("CREATE TABLE t (id BIGINT PRIMARY KEY, n INTEGER)", DIFFER),
        ("CREATE TABLE t (id TEXT PRIMARY KEY, n INTEGER)", DIFFER),
        ("CREATE TABLE t (id INTEGER, n INTEGER, PRIMARY KEY (id, n))", DIFFER),
        ("CREATE TABLE t (id INT NOT NULL PRIMARY KEY, n INTEGER)", SAME),
    ] {
        assert_eq!(lite.label(null_key[0], null_key[1], ddl), want, "{ddl}");
    }

    let two = "CREATE TABLE s (id INTEGER PRIMARY KEY, team INTEGER, pay INTEGER); \
               CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT)";
    // A WITH query that names itself is a recursive one, with the word RECURSIVE or without, and
    // a query of a WITH is in reach of the ones before it.
    lite.expect(
        "WITH s AS (SELECT 1 AS id UNION SELECT id FROM s) SELECT id FROM s",
        "SELECT 1 AS id UNION SELECT id FROM s",
        two,
        "NOT-EQUIVALENT",
    );
    lite.expect(
        "WITH s AS (SELECT 1 AS id UNION SELECT id FROM s) SELECT id FROM s",
        "SELECT 1 AS id",
        two,
        "NO-COUNTEREXAMPLE",
    );
    lite.expect(
        "WITH a AS (SELECT id FROM team), team AS (SELECT id FROM s WHERE pay = 1) SELECT id FROM a",
        "SELECT id FROM team",
        two,
        "NOT-EQUIVALENT",
    );
    lite.expect(
        "WITH a AS (SELECT id FROM team), team AS (SELECT id FROM s WHERE pay = 1) SELECT id FROM a",
        "SELECT id FROM s WHERE pay = 1",
        two,
        "NO-COUNTEREXAMPLE",
    );
    // An ORDER BY name that is no alias is looked up among the tables: two that have it are an
    // error, where PostgreSQL reads the select item of that name.
    lite.refused(
        "SELECT s.id FROM s JOIN team ON s.team = team.id ORDER BY id",
        "SELECT s.id FROM s JOIN team ON s.team = team.id ORDER BY 1",
        two,
        "ERROR:ambiguous column name: id",
    );
    // Under a set operation the name is the first select item that is that column, under any
    // alias: here the first, where the item named id is the second.
    let by_name = "SELECT id AS x, id FROM s UNION SELECT pay, team FROM s ORDER BY id";
    let by_place = |n: usize| format!("SELECT id AS x, id FROM s UNION SELECT pay, team FROM s ORDER BY {n}");
    lite.expect_sorted(by_name, &by_place(1), two, [Some(&[0]), Some(&[0])], 2, "NO-COUNTEREXAMPLE");
    lite.expect_sorted(by_name, &by_place(2), two, [Some(&[1]), Some(&[1])], 2, "NOT-EQUIVALENT-ORDER");
    // And a name the first query does not return is looked up in the next, where PostgreSQL has
    // an error.
    lite.expect_sorted(
        "SELECT pay AS p FROM s UNION SELECT id FROM s ORDER BY id",
        "SELECT pay AS p FROM s UNION SELECT id FROM s ORDER BY 1",
        two,
        [Some(&[0]), Some(&[0])],
        1,
        "NO-COUNTEREXAMPLE",
    );
    // A chain of set operations is grouped from the left, INTERSECT like the others.
    lite.expect(
        "SELECT id FROM s UNION SELECT id FROM team INTERSECT SELECT id FROM team",
        "SELECT id FROM team",
        two,
        "NO-COUNTEREXAMPLE",
    );
    // An ON may name a table to its right, which the frontend refuses.
    lite.expect(
        "SELECT a.id FROM s a JOIN s b ON a.id = c.id JOIN s c ON b.id = c.id",
        "SELECT id FROM s",
        two,
        "NO-COUNTEREXAMPLE",
    );
    // And it reads the name there before it reads it in a query around: `pay` in the first ON
    // below is the pay of `c`, the table after the join, and not that of the `s` the subquery is
    // run for. So the name is not left to the query around.
    let within = |on: &str| format!("SELECT id, (SELECT COUNT(*) FROM team a JOIN team b ON {on} JOIN s c ON c.id = 1) FROM s");
    lite.expect(&within("b.id = pay"), &within("b.id = c.pay"), two, "NO-COUNTEREXAMPLE");
    lite.expect(&within("b.id = pay"), &within("b.id = s.pay"), two, "NOT-EQUIVALENT");
    // Of a LEFT JOIN it is an error, and so is a name a table before the join has too.
    lite.refused(&within("b.id = pay").replace("JOIN team b", "LEFT JOIN team b"), "SELECT id, 0 FROM s", two, "ERROR:ON clause references tables to its right");
    lite.refused(&within("b.id = id"), "SELECT id, 0 FROM s", two, "ERROR:ambiguous column name: id");
    // A HAVING is taken of an aggregate query alone, which an aggregate in the HAVING does not
    // make of a query: one among the select items does, and a GROUP BY.
    for q in ["SELECT 1 FROM s HAVING COUNT(*) > 0", "SELECT id FROM s WHERE id = 1 HAVING COUNT(*) > 0", "SELECT DISTINCT 1 FROM s HAVING MAX(pay) > 0"] {
        lite.refused(q, "SELECT 1 FROM s", two, "ERROR:HAVING clause on a non-aggregate query");
    }
    lite.expect("SELECT COUNT(*) FROM s HAVING COUNT(*) >= 0", "SELECT COUNT(*) FROM s", two, "NO-COUNTEREXAMPLE");
    lite.expect("SELECT 1 FROM s GROUP BY team HAVING COUNT(*) > 0", "SELECT 1 FROM s GROUP BY team", two, "NO-COUNTEREXAMPLE");

    // A column in parentheses is the column, and a derived table's column of it has its name: the
    // `id` below is the derived table's, and not that of the `s` around.
    let over = |item: &str, cond: &str| format!("SELECT id FROM s WHERE EXISTS (SELECT 1 FROM (SELECT {item} FROM team) AS d WHERE {cond})");
    for item in ["(id)", "((id))", "(team.id)"] {
        lite.expect(&over(item, "id = 1"), &over("id", "d.id = 1"), two, "NO-COUNTEREXAMPLE");
        lite.expect(&over(item, "id = 1"), &over("id AS x", "s.id = 1"), two, "NOT-EQUIVALENT");
    }
    // Any other item with no alias is named after its text as written, which a name in quotes
    // spells, in either case of its letters: `[id - 0]` below is the derived table's column, and
    // not the column of that name that `o`, the table around, has. The blanks are part of the
    // name: `[id-0]` is no column of the derived table, and is read off `o`.
    let texts = "CREATE TABLE o (k INTEGER PRIMARY KEY, [id - 0] INTEGER, [id-0] INTEGER, [count(id)] INTEGER, [1] INTEGER); \
                 CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT)";
    let over = |item: &str, cond: &str| format!("SELECT k FROM o WHERE EXISTS (SELECT 1 FROM (SELECT {item} FROM team) AS d WHERE {cond})");
    for (item, name) in [("id - 0", "[id - 0]"), ("id - 0", "[ID - 0]"), ("COUNT(id)", "[count(id)]"), ("COUNT(id)", "\"COUNT(ID)\""), ("1", "[1]")] {
        lite.expect(&over(item, &format!("{name} = 1")), &over(&format!("{item} AS x"), "d.x = 1"), texts, "NO-COUNTEREXAMPLE");
        lite.expect(&over(item, &format!("{name} = 1")), &over(&format!("{item} AS x"), &format!("o.{name} = 1")), texts, "NOT-EQUIVALENT");
    }
    lite.expect(&over("id - 0", "[id-0] = 1"), &over("id - 0 AS x", "o.[id-0] = 1"), texts, "NO-COUNTEREXAMPLE");
    lite.expect(&over("id - 0", "[id-0] = 1"), &over("id - 0 AS x", "d.x = 1"), texts, "NOT-EQUIVALENT");
}

/// The spellings of SQLite's own that the frontend's dialect reads as what they say, asked of
/// SQLite: `==`, `IIF`, `IFNULL`, a comma between tables, a name in double quotes that names
/// nothing, `VIRTUAL` and `MATCH` as names, and an index.
#[test]
fn sqlite_reads_its_own_spellings_as_the_frontends_dialect_does() {
    let lite = Lite::open();
    let two = "CREATE TABLE s (id INTEGER PRIMARY KEY, name TEXT, team INTEGER, pay INTEGER, code TEXT); \
               CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT)";
    for (own, shared) in [
        ("SELECT id FROM s WHERE pay == 1 AND name == 'a'", "SELECT id FROM s WHERE pay = 1 AND name = 'a'"),
        ("SELECT IIF(pay > 1, 'a', 'b') FROM s", "SELECT CASE WHEN pay > 1 THEN 'a' ELSE 'b' END FROM s"),
        ("SELECT iif(pay > 1, name) FROM s", "SELECT CASE WHEN pay > 1 THEN name END FROM s"),
        (
            "SELECT IIF(pay > 1, 'a', pay > 0, 'b', 'c') FROM s",
            "SELECT CASE WHEN pay > 1 THEN 'a' WHEN pay > 0 THEN 'b' ELSE 'c' END FROM s",
        ),
        (
            "SELECT IIF(pay > 1, 'a', pay > 0, 'b') FROM s",
            "SELECT CASE WHEN pay > 1 THEN 'a' WHEN pay > 0 THEN 'b' END FROM s",
        ),
        ("SELECT IFNULL(name, 'x'), ifnull(pay, team) FROM s", "SELECT COALESCE(name, 'x'), COALESCE(pay, team) FROM s"),
        // A comma is a join with no ON, grouped from the left with the joins beside it: the ON
        // of a join after it reads the table before it.
        ("SELECT a.id FROM s a, team t WHERE a.team = t.id", "SELECT a.id FROM s a CROSS JOIN team t WHERE a.team = t.id"),
        (
            "SELECT a.id, t.id FROM s a, s b JOIN team t ON a.team = t.id",
            "SELECT a.id, t.id FROM s a CROSS JOIN s b JOIN team t ON a.team = t.id",
        ),
        (
            "SELECT a.id, t.id FROM s a, s b LEFT JOIN team t ON a.team = t.id, team u",
            "SELECT a.id, t.id FROM s a CROSS JOIN s b LEFT JOIN team t ON a.team = t.id CROSS JOIN team u",
        ),
        // A name in double quotes that names nothing is the string.
        ("SELECT id FROM s WHERE name = \"a\" OR code IN (\"b\", \"C\")", "SELECT id FROM s WHERE name = 'a' OR code IN ('b', 'C')"),
        ("SELECT \"zz\", id FROM s", "SELECT 'zz', id FROM s"),
    ] {
        lite.expect(own, shared, two, "NO-COUNTEREXAMPLE");
    }
    lite.refused("SELECT IIF(pay > 1) FROM s", "SELECT id FROM s", two, "ERROR:");
    lite.refused("SELECT IFNULL(pay) FROM s", "SELECT id FROM s", two, "ERROR:");
    lite.refused("SELECT IFNULL(pay, 1, 2) FROM s", "SELECT id FROM s", two, "ERROR:");

    // What a name in double quotes names, it is, and no string: a column, an alias of the select
    // list, a column of a derived table called by its item's text, with a comment in it, or by a
    // name SQLite makes up. Each pair is the name against the thing it names, and then against
    // the string. (A row id's name the engine does not compare, and the frontend does not read.)
    for (name, named, string) in [
        ("SELECT id FROM s WHERE name = \"code\"", "SELECT id FROM s WHERE name = code", "SELECT id FROM s WHERE name = 'code'"),
        ("SELECT pay AS zz FROM s WHERE \"zz\" = 1", "SELECT pay FROM s WHERE pay = 1", "SELECT pay FROM s WHERE 'zz' = 1"),
        (
            "SELECT * FROM (SELECT COUNT(*) FROM s) WHERE \"COUNT(*)\" > 1",
            "SELECT * FROM (SELECT COUNT(*) AS n FROM s) WHERE n > 1",
            "SELECT * FROM (SELECT COUNT(*) AS n FROM s) WHERE 'COUNT(*)' > 1",
        ),
        (
            "SELECT * FROM (SELECT COUNT(*) /* k */ FROM s) WHERE \"COUNT(*) /* k */\" > 1",
            "SELECT * FROM (SELECT COUNT(*) AS n FROM s) WHERE n > 1",
            "SELECT * FROM (SELECT COUNT(*) AS n FROM s) WHERE 'COUNT(*) /* k */' > 1",
        ),
        (
            "SELECT * FROM (SELECT id, id FROM s) WHERE \"id:1\" = 1",
            "SELECT id, id FROM s WHERE id = 1",
            "SELECT id, id FROM s WHERE 'id:1' = 1",
        ),
        // A select item that is such a name is the string, and its column is called by the text.
        (
            "SELECT a.id FROM s a LEFT JOIN (SELECT \"zz\", id FROM team) d ON d.id = a.team WHERE \"zz\" IS NULL",
            "SELECT a.id FROM s a LEFT JOIN (SELECT 'zz' AS z, id FROM team) d ON d.id = a.team WHERE d.z IS NULL",
            "SELECT a.id FROM s a LEFT JOIN (SELECT 'zz' AS z, id FROM team) d ON d.id = a.team WHERE 'zz' IS NULL",
        ),
        (
            "SELECT a.id FROM s a LEFT JOIN (SELECT (\"zz\"), id FROM team) d ON d.id = a.team WHERE \"ZZ\" IS NULL",
            "SELECT a.id FROM s a LEFT JOIN (SELECT 'zz' AS z, id FROM team) d ON d.id = a.team WHERE d.z IS NULL",
            "SELECT a.id FROM s a LEFT JOIN (SELECT 'zz' AS z, id FROM team) d ON d.id = a.team WHERE 'zz' IS NULL",
        ),
    ] {
        lite.expect(name, named, two, "NO-COUNTEREXAMPLE");
        lite.expect(name, string, two, "NOT-EQUIVALENT");
    }
    // After IN it is a table's name.
    lite.refused("SELECT id FROM s WHERE pay IN \"zz\"", "SELECT id FROM s", two, "ERROR:no such table: zz");

    // `VIRTUAL` and `MATCH` are names where the grammar has no place for the keyword: `MATCH`
    // after each word the frontend reads it as a name after, and after each sign.
    let words = "CREATE TABLE schools (id INTEGER PRIMARY KEY, Virtual TEXT); \
                 CREATE TABLE IF NOT EXISTS Match (id INTEGER PRIMARY KEY, Match INTEGER, home INTEGER); \
                 CREATE TABLE fan (id INTEGER PRIMARY KEY, m INTEGER REFERENCES Match (id))";
    let after = [
        ("ALL", "SELECT ALL Match FROM \"match\""),
        ("AND", "SELECT id FROM \"match\" WHERE id = 1 AND Match = 2"),
        ("AS", "SELECT id AS Match FROM \"match\""),
        ("BETWEEN", "SELECT id FROM \"match\" WHERE id BETWEEN Match AND 3"),
        ("BY", "SELECT COUNT(*) FROM \"match\" GROUP BY Match"),
        ("CASE", "SELECT CASE Match WHEN 1 THEN 2 END FROM \"match\""),
        ("DISTINCT", "SELECT DISTINCT Match FROM \"match\""),
        ("ELSE", "SELECT CASE WHEN id = 1 THEN 2 ELSE Match END FROM \"match\""),
        // In the tables above.
        ("EXISTS", ""),
        ("FROM", "SELECT id FROM Match"),
        ("HAVING", "SELECT id FROM \"match\" GROUP BY id, \"match\" HAVING Match > 1"),
        ("JOIN", "SELECT s.id FROM schools s JOIN Match ON \"match\".home = s.id"),
        ("ON", "SELECT s.id FROM schools s JOIN \"match\" m ON Match = s.id"),
        ("OR", "SELECT id FROM \"match\" WHERE id = 1 OR Match = 2"),
        ("REFERENCES", ""),
        ("SELECT", "SELECT Match FROM \"match\""),
        ("TABLE", ""),
        ("THEN", "SELECT CASE WHEN id = 1 THEN Match END FROM \"match\""),
        ("WHEN", "SELECT CASE id WHEN Match THEN 1 END FROM \"match\""),
        ("WHERE", "SELECT id FROM \"match\" WHERE Match = 1"),
    ];
    assert_eq!(after.map(|(word, _)| word), sqleq::sqlite::BEFORE_MATCH_AS_A_NAME);
    let signs = [
        "SELECT COUNT(Match) FROM \"match\"",
        "SELECT id, Match FROM \"match\"",
        "SELECT \"match\".Match FROM \"match\"",
        "SELECT id FROM \"match\" WHERE id = Match",
        "SELECT id FROM \"match\" WHERE id == Match",
        "SELECT id FROM \"match\" WHERE id <> Match",
        "SELECT id FROM \"match\" WHERE id != Match",
        "SELECT id FROM \"match\" WHERE id < Match",
        "SELECT id FROM \"match\" WHERE id > Match",
        "SELECT id FROM \"match\" WHERE id <= Match",
        "SELECT id FROM \"match\" WHERE id >= Match",
        "SELECT Virtual, s.Virtual FROM schools s WHERE Virtual = 'a' AND NOT Virtual = 'b' GROUP BY Virtual ORDER BY Virtual",
        "SELECT id Virtual FROM schools",
    ];
    for bare in after.iter().map(|(_, q)| *q).filter(|q| !q.is_empty()).chain(signs) {
        let quoted = bare.replace("Match", "\"match\"").replace("Virtual", "\"virtual\"");
        assert_ne!(bare, quoted);
        lite.expect(bare, &quoted, words, "NO-COUNTEREXAMPLE");
    }
    // After a value it is the operator, which this SQLite has no function for.
    let o = lite.label("SELECT id FROM schools WHERE Virtual MATCH 'x'", "SELECT id FROM schools", words);
    assert_ne!(kind(&o), SAME, "{o}");

    // A UNIQUE index is a key of its columns, which holds any number of NULLs, and a FOREIGN KEY
    // may point at it, created before the index or after. An index that is not UNIQUE is no key.
    let twice = ["SELECT a.id FROM t a JOIN t b ON a.n = b.n AND a.id <> b.id", "SELECT id FROM t WHERE 1 = 0"];
    let nulls = ["SELECT a.id FROM t a JOIN t b ON a.n IS NULL AND b.n IS NULL AND a.id <> b.id", "SELECT id FROM t WHERE 1 = 0"];
    let unique = "CREATE TABLE t (id INTEGER PRIMARY KEY, n INTEGER); CREATE UNIQUE INDEX IF NOT EXISTS i ON t (n DESC)";
    lite.expect(twice[0], twice[1], unique, "NO-COUNTEREXAMPLE");
    lite.expect(nulls[0], nulls[1], unique, "NOT-EQUIVALENT");
    lite.expect(twice[0], twice[1], &unique.replace("UNIQUE ", ""), "NOT-EQUIVALENT");
    let orphan = ["SELECT id FROM c WHERE w IS NOT NULL AND NOT EXISTS (SELECT 1 FROM p WHERE p.w = c.w)", "SELECT id FROM c WHERE 1 = 0"];
    let any = ["SELECT id FROM c WHERE w IS NOT NULL", "SELECT id FROM c WHERE 1 = 0"];
    let (parent, index) = ("CREATE TABLE p (id INTEGER PRIMARY KEY, w TEXT)", "CREATE UNIQUE INDEX pw ON p (w)");
    let child = "CREATE TABLE c (id INTEGER PRIMARY KEY, w TEXT REFERENCES p (w))";
    for ddl in [format!("{parent}; {index}; {child}"), format!("{parent}; {child}; {index}")] {
        lite.expect(orphan[0], orphan[1], &ddl, "NO-COUNTEREXAMPLE");
        lite.expect(any[0], any[1], &ddl, "NOT-EQUIVALENT");
    }
    // In double quotes, what is no column of the table is a string, and a UNIQUE index over it
    // leaves the table one row at most.
    let one_row = ["SELECT a.id FROM t a JOIN t b ON a.id <> b.id", "SELECT id FROM t WHERE 1 = 0"];
    lite.expect(one_row[0], one_row[1], &format!("{NULLABLE}; CREATE UNIQUE INDEX i ON t (\"zz\")"), "NO-COUNTEREXAMPLE");
    lite.expect(one_row[0], one_row[1], NULLABLE, "NOT-EQUIVALENT");
    // A table and an index have one name between them, and none begins with `sqlite_`.
    let q = "SELECT id FROM t";
    for (ddl, said) in [
        (format!("{NULLABLE}; CREATE INDEX T ON t (a)"), "ERROR:ddl: there is already a table named"),
        (format!("{NULLABLE}; CREATE INDEX i ON t (a); CREATE INDEX I ON t (id)"), "ERROR:ddl: index I already exists"),
        (format!("{NULLABLE}; CREATE INDEX i ON t (a); CREATE TABLE I (b INTEGER)"), "ERROR:ddl: there is already an index named"),
        (format!("{NULLABLE}; CREATE INDEX sqlite_i ON t (a)"), "ERROR:ddl: object name reserved for internal use"),
        (format!("{NULLABLE}; CREATE TABLE SQLite_u (b INTEGER)"), "ERROR:ddl: object name reserved for internal use"),
        (format!("{NULLABLE}; CREATE INDEX i ON u (a)"), "ERROR:ddl: no such table"),
    ] {
        lite.refused(q, q, &ddl, said);
    }
}

/// What the frontend's dialect reads of a `LIMIT`, asked of SQLite: `LIMIT m, n` is `LIMIT n
/// OFFSET m`, a NULL is first where the key ascends, the top row of a sorted column is its `MIN`
/// or `MAX` where no NULL comes first, an aggregate that is no select item sorts the groups, and
/// each count the dialect refuses is one SQLite reads otherwise or rejects. The keys hold a key
/// of the rows, so that the rows a slice keeps are the query's own and are compared.
#[test]
fn sqlite_slices_as_the_frontends_dialect_reads_a_slice() {
    let lite = Lite::open();
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER NOT NULL, b INTEGER, s TEXT, f REAL, d DATE); \
               CREATE TABLE u (k TEXT PRIMARY KEY, n INTEGER NOT NULL, w VARCHAR(8) UNIQUE)";
    let top = |slice: &str| format!("SELECT id, ({slice}) FROM t");
    for (a, b, want) in [
        // The two spellings of a count and an offset, and an offset of no row.
        ("SELECT id FROM t ORDER BY id LIMIT 1, 2".to_string(), "SELECT id FROM t ORDER BY id LIMIT 2 OFFSET 1".to_string(), SAME),
        ("SELECT id FROM t ORDER BY id LIMIT 1, 2".into(), "SELECT id FROM t ORDER BY id LIMIT 1 OFFSET 2".into(), DIFFER),
        ("SELECT id FROM t ORDER BY id LIMIT 0, 2".into(), "SELECT id FROM t ORDER BY id LIMIT 2".into(), SAME),
        ("SELECT id FROM t ORDER BY id LIMIT 2 OFFSET 0".into(), "SELECT id FROM t ORDER BY id LIMIT 2".into(), SAME),
        ("SELECT id FROM t ORDER BY id LIMIT 2 OFFSET 1".into(), "SELECT id FROM t ORDER BY id LIMIT 2".into(), DIFFER),
        ("SELECT id FROM t ORDER BY id LIMIT 0".into(), "SELECT id FROM t WHERE 1 = 0".into(), SAME),
        // A NULL sorts below every value: first ascending, last descending, unless the key says.
        ("SELECT b FROM t ORDER BY b LIMIT 1".into(), "SELECT b FROM t ORDER BY b ASC NULLS FIRST LIMIT 1".into(), SAME),
        ("SELECT b FROM t ORDER BY b LIMIT 1".into(), "SELECT b FROM t ORDER BY b NULLS LAST LIMIT 1".into(), DIFFER),
        ("SELECT b FROM t ORDER BY b DESC LIMIT 1".into(), "SELECT b FROM t ORDER BY b DESC NULLS LAST LIMIT 1".into(), SAME),
        ("SELECT b FROM t ORDER BY b DESC LIMIT 1".into(), "SELECT b FROM t ORDER BY b DESC NULLS FIRST LIMIT 1".into(), DIFFER),
        ("SELECT s, id FROM t ORDER BY s, id LIMIT 2".into(), "SELECT s, id FROM t ORDER BY s NULLS FIRST, id LIMIT 2".into(), SAME),
        ("SELECT s, id FROM t ORDER BY s, id LIMIT 2".into(), "SELECT s, id FROM t ORDER BY s NULLS LAST, id LIMIT 2".into(), DIFFER),
        // The top row of a column sorted downwards is its greatest value, of each kind.
        (top("SELECT b FROM t ORDER BY b DESC LIMIT 1"), top("SELECT MAX(b) FROM t"), SAME),
        (top("SELECT s FROM t ORDER BY 1 DESC LIMIT 1"), top("SELECT MAX(s) FROM t"), SAME),
        (top("SELECT f AS x FROM t ORDER BY x DESC LIMIT 1"), top("SELECT MAX(f) FROM t"), SAME),
        (top("SELECT d FROM t ORDER BY d DESC, id LIMIT 1"), top("SELECT MAX(d) FROM t"), SAME),
        (top("SELECT b FROM t i WHERE i.a = t.a ORDER BY b DESC LIMIT 1"), top("SELECT MAX(b) FROM t i WHERE i.a = t.a"), SAME),
        // Sorted upwards it is the least where no NULL comes first, and a NULL where one does.
        (top("SELECT b FROM t ORDER BY b LIMIT 1"), top("SELECT MIN(b) FROM t"), DIFFER),
        (top("SELECT b FROM t ORDER BY b NULLS LAST LIMIT 1"), top("SELECT MIN(b) FROM t"), SAME),
        (top("SELECT b FROM t WHERE b IS NOT NULL ORDER BY b LIMIT 1"), top("SELECT MIN(b) FROM t"), SAME),
        (top("SELECT b FROM t ORDER BY b DESC NULLS FIRST LIMIT 1"), top("SELECT MAX(b) FROM t"), DIFFER),
        (top("SELECT a FROM t ORDER BY a LIMIT 1"), top("SELECT MIN(a) FROM t"), SAME),
        (top("SELECT id FROM t ORDER BY id LIMIT 1"), top("SELECT MIN(id) FROM t"), SAME),
        // A key that is no row id holds NULL, and so does a UNIQUE column.
        (top("SELECT k FROM u ORDER BY k LIMIT 1"), top("SELECT MIN(k) FROM u"), DIFFER),
        (top("SELECT w FROM u ORDER BY w LIMIT 1"), top("SELECT MIN(w) FROM u"), DIFFER),
        (top("SELECT k FROM u ORDER BY k DESC LIMIT 1"), top("SELECT MAX(k) FROM u"), SAME),
        // The second row is not the greatest, and a slice of no row is NULL.
        (top("SELECT id FROM t ORDER BY id DESC LIMIT 1 OFFSET 1"), top("SELECT MAX(id) FROM t"), DIFFER),
        (top("SELECT id FROM t ORDER BY id LIMIT 0"), "SELECT id, NULL FROM t".into(), SAME),
        // Groups sorted by an aggregate the select list does not hold.
        (
            "SELECT a FROM t GROUP BY a ORDER BY COUNT(*) DESC, a LIMIT 1".into(),
            "SELECT x.a FROM (SELECT a, COUNT(*) AS c FROM t GROUP BY a) x ORDER BY x.c DESC, x.a LIMIT 1".into(),
            SAME,
        ),
        (
            "SELECT a FROM t GROUP BY a ORDER BY MAX(b), a LIMIT 2".into(),
            "SELECT x.a FROM (SELECT a, MAX(b) AS m FROM t GROUP BY a) x ORDER BY x.m NULLS FIRST, x.a LIMIT 2".into(),
            SAME,
        ),
        (
            "SELECT a FROM t GROUP BY a ORDER BY MAX(b), a LIMIT 2".into(),
            "SELECT x.a FROM (SELECT a, MAX(b) AS m FROM t GROUP BY a) x ORDER BY x.m NULLS LAST, x.a LIMIT 2".into(),
            DIFFER,
        ),
        (
            "SELECT a FROM t GROUP BY a ORDER BY COUNT(*) DESC, a LIMIT 1".into(),
            "SELECT a FROM t GROUP BY a ORDER BY COUNT(b) DESC, a LIMIT 1".into(),
            DIFFER,
        ),
        // The counts the dialect refuses: a negative one is no bound, a whole float and a string
        // that reads as a number are that number, and a negative offset skips nothing.
        ("SELECT id FROM t ORDER BY id LIMIT -1".into(), "SELECT id FROM t ORDER BY id".into(), SAME),
        ("SELECT id FROM t ORDER BY id LIMIT -1 OFFSET 1".into(), "SELECT id FROM t WHERE id > (SELECT MIN(id) FROM t) ORDER BY id".into(), SAME),
        ("SELECT id FROM t ORDER BY id LIMIT 2.0".into(), "SELECT id FROM t ORDER BY id LIMIT 2".into(), SAME),
        ("SELECT id FROM t ORDER BY id LIMIT '2'".into(), "SELECT id FROM t ORDER BY id LIMIT 2".into(), SAME),
        ("SELECT id FROM t ORDER BY id LIMIT 1 + 1".into(), "SELECT id FROM t ORDER BY id LIMIT 2".into(), SAME),
        ("SELECT id FROM t ORDER BY id LIMIT 2 OFFSET -3".into(), "SELECT id FROM t ORDER BY id LIMIT 2".into(), SAME),
    ] {
        lite.expect(&a, &b, ddl, want);
    }
    // And what SQLite rejects.
    for rejected in [
        "SELECT id FROM t LIMIT 2.5",
        "SELECT id FROM t LIMIT NULL",
        "SELECT id FROM t LIMIT 'two'",
        "SELECT id FROM t LIMIT ALL",
        "SELECT id FROM t OFFSET 2",
        "SELECT id FROM t LIMIT 2 OFFSET 1 ROWS",
        "SELECT id FROM t FETCH FIRST 2 ROWS ONLY",
        "SELECT id FROM t LIMIT a",
        "SELECT a FROM t GROUP BY a ORDER BY COUNT(*) DESC, 2 LIMIT 1",
        "SELECT id FROM t LIMIT 1 UNION SELECT id FROM t",
    ] {
        let label = lite.label(rejected, "SELECT id FROM t", ddl);
        assert!(label.starts_with("ERROR:") || label.starts_with("NOT-COMPARABLE"), "{label}\n  {rejected}");
    }
}

/// What the frontend's dialect reads of arithmetic, asked of SQLite. This engine compares two
/// floats as numbers, to a tolerance, so each fact that is about the last bit of a float or
/// about how a number is held is asked as a comparison SQLite makes itself: the rows of any
/// instance for which the fact fails are counted, against a count of no rows.
#[test]
fn sqlite_computes_as_the_frontends_dialect_reads_arithmetic() {
    let lite = Lite::open();
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, b INTEGER, x REAL, y REAL, s TEXT, d DATE)";
    let none = "SELECT COUNT(*) FROM t WHERE id <> id";
    // No row of any instance is one `failing` holds of; some row of some instance is.
    let never = |failing: &str| lite.expect(&format!("SELECT COUNT(*) FROM t WHERE {failing}"), none, ddl, SAME);
    let sometimes = |holding: &str| lite.expect(&format!("SELECT COUNT(*) FROM t WHERE {holding}"), none, ddl, DIFFER);

    // Integer arithmetic past 64 bits is a float, and one no integer of 64 bits is next to but
    // the least. A quotient leaves 64 bits by one divisor, and a remainder never.
    sometimes("typeof(a + b) = 'real'");
    sometimes("typeof(a - b) = 'real'");
    sometimes("typeof(a * b) = 'real'");
    sometimes("typeof(-a) = 'real'");
    sometimes("typeof(a / b) = 'real'");
    sometimes("typeof(a / -1) = 'real'");
    never("typeof(a + b) = 'real' AND ABS(a + b) < 9223372036854775808.0");
    never("typeof(a - b) = 'real' AND ABS(a - b) < 9223372036854775808.0");
    never("typeof(a * b) = 'real' AND ABS(a * b) < 9223372036854775808.0");
    never("typeof(a / b) = 'real' AND a / b <> 9223372036854775808.0");
    never("typeof(a % b) = 'real'");
    never("typeof(a / 2) = 'real' OR typeof(a / -2) = 'real' OR typeof(a / 1) = 'real' OR typeof(a / 1000000000000000000) = 'real'");
    // The float past the low end is equal to the least integer, and arithmetic tells the two
    // apart: the reason the plan reads arithmetic over a result by its spelling.
    sometimes("a - 1 = a AND (a - 1) + 1 <> a + 1");
    sometimes("(a + b) + id <> a + (b + id)");
    sometimes("(a + 1) - 1 <> a");
    // `+` and `*` give one result with their operands either way round, held one way.
    never("a + b <> b + a OR typeof(a + b) <> typeof(b + a)");
    never("a * b <> b * a OR typeof(a * b) <> typeof(b * a)");
    never("x + y <> y + x OR x * y <> y * x");
    // NULL of a NULL operand, of a zero divisor, and of nothing else.
    never("(a + b IS NULL) <> (a IS NULL OR b IS NULL) OR (a - b IS NULL) <> (a IS NULL OR b IS NULL)");
    never("(a * b IS NULL) <> (a IS NULL OR b IS NULL) OR (-a IS NULL) <> (a IS NULL)");
    never("(a / b IS NULL) <> (a IS NULL OR b IS NULL OR b = 0) OR (a % b IS NULL) <> (a IS NULL OR b IS NULL OR b = 0)");
    never("a / 0 IS NOT NULL OR a % 0 IS NOT NULL OR x / 0 IS NOT NULL OR x / 0.0 IS NOT NULL");

    // Beside a float an integer is the float of it, on either side of each operator.
    for op in ["+", "-", "*", "/"] {
        never(&format!("a {op} x <> CAST(a AS REAL) {op} x OR (a {op} x IS NULL) <> (CAST(a AS REAL) {op} x IS NULL)"));
        never(&format!("x {op} a <> x {op} CAST(a AS REAL) OR (x {op} a IS NULL) <> (x {op} CAST(a AS REAL) IS NULL)"));
        never(&format!("typeof(a {op} x) NOT IN ('real', 'null')"));
    }
    never("x * 100 <> x * 100.0 OR x / 2 <> x / 2.0 OR x + 1 <> x + 1.0 OR 3 - x <> 3.0 - x");
    // A float times 1.0 and over 1.0 is the float, and an integer times 1.0 the float of it.
    never("x * 1.0 <> x OR 1.0 * x <> x OR x / 1.0 <> x");
    never("a * 1.0 <> CAST(a AS REAL) OR 1.0 * a <> CAST(a AS REAL) OR a / 1.0 <> CAST(a AS REAL)");
    never("typeof(a * 1.0) NOT IN ('real', 'null') OR typeof(CAST(a AS REAL)) NOT IN ('real', 'null')");
    never("CAST(a + b AS REAL) <> (a + b) * 1.0");
    // The remainder of a float is of the integers of the two, and a float.
    never("x % a <> CAST(CAST(x AS INTEGER) % a AS REAL) OR a % x <> CAST(a % CAST(x AS INTEGER) AS REAL)");
    never("x % y <> CAST(CAST(x AS INTEGER) % CAST(y AS INTEGER) AS REAL)");
    never("typeof(x % a) NOT IN ('real', 'null') OR typeof(a % x) NOT IN ('real', 'null')");
    never("(x % a IS NULL) <> (CAST(x AS INTEGER) % a IS NULL) OR (a % x IS NULL) <> (a % CAST(x AS INTEGER) IS NULL)");
    never("-x <> 0.0 - x");

    // A cast to INTEGER is one, ROUND is always a float, and of an integer the float of it; it
    // reads no more than 30 digits and a negative count as none.
    never("typeof(CAST(x AS INTEGER)) NOT IN ('integer', 'null') OR typeof(CAST(a + b AS INTEGER)) NOT IN ('integer', 'null')");
    never("typeof(ROUND(x)) NOT IN ('real', 'null') OR typeof(ROUND(x, 2)) NOT IN ('real', 'null')");
    never("typeof(ROUND(a)) NOT IN ('real', 'null') OR ROUND(a) <> CAST(a AS REAL) OR ROUND(a, 2) <> CAST(a AS REAL)");
    never("ROUND(x, 31) <> ROUND(x, 30) OR ROUND(x, 0) <> ROUND(x) OR ROUND(x, -1) <> ROUND(x)");
    never("ABS(a) <> CASE WHEN a < 0 THEN -a ELSE a END OR ABS(x) <> CASE WHEN x < 0 THEN -x ELSE x END");

    // A condition is the integer 1 or 0, or NULL, and a number is a condition: true where it is
    // not 0, an integer and a float alike.
    let truth = |c: &str| format!("CASE WHEN {c} THEN 1 WHEN NOT ({c}) THEN 0 END");
    for c in ["a > 1", "a = b", "a IS NULL", "s = 'a'", "a IN (1, 2)", "a BETWEEN 1 AND 2", "x > 1.5", "a > 1 AND b > 1", "NOT a > 1"] {
        never(&format!("({c}) IS NOT {} OR typeof({c}) NOT IN ('integer', 'null')", truth(c)));
    }
    for (a, b) in [
        ("SELECT id FROM t WHERE a", "SELECT id FROM t WHERE a <> 0"),
        ("SELECT id FROM t WHERE x", "SELECT id FROM t WHERE x <> 0"),
        ("SELECT id FROM t WHERE NOT a", "SELECT id FROM t WHERE NOT a <> 0"),
        ("SELECT id FROM t WHERE x AND a", "SELECT id FROM t WHERE x <> 0 AND a <> 0"),
        ("SELECT id FROM t WHERE x - 0.5", "SELECT id FROM t WHERE x - 0.5 <> 0"),
        ("SELECT id, CASE WHEN a THEN 1 ELSE 2 END, IIF(x, 1, 2) FROM t", "SELECT id, CASE WHEN a <> 0 THEN 1 ELSE 2 END, IIF(x <> 0, 1, 2) FROM t"),
        ("SELECT b, SUM(a > 1), COUNT(a > 1) FROM t GROUP BY b", "SELECT b, SUM(CASE WHEN a > 1 THEN 1 WHEN a <= 1 THEN 0 END), COUNT(a) FROM t GROUP BY b"),
        ("SELECT id, NULLIF(a, 0), NULLIF(x, 0) FROM t", "SELECT id, CASE WHEN a = 0 THEN NULL ELSE a END, CASE WHEN x = 0 THEN NULL ELSE x END FROM t"),
    ] {
        lite.expect(a, b, ddl, SAME);
    }
    // SQLite ranks `=` below `<`, and `NOT` below both; a condition as an operand is read in
    // parentheses only.
    lite.expect("SELECT id FROM t WHERE a = b < 3", "SELECT id FROM t WHERE a = (b < 3)", ddl, SAME);
    lite.expect("SELECT id FROM t WHERE a = b < 3", "SELECT id FROM t WHERE (a = b) < 3", ddl, DIFFER);
    lite.expect("SELECT id FROM t WHERE NOT (a > 1) = 1", "SELECT id FROM t WHERE NOT ((a > 1) = 1)", ddl, SAME);

    // An average of integers is the float of their sum over their count, of each group, and so
    // is one of the distinct ones.
    lite.expect("SELECT b, AVG(a) FROM t GROUP BY b", "SELECT b, CAST(SUM(a) AS REAL) / COUNT(a) FROM t GROUP BY b", ddl, SAME);
    lite.expect("SELECT b, AVG(DISTINCT a) FROM t GROUP BY b", "SELECT b, CAST(SUM(DISTINCT a) AS REAL) / COUNT(DISTINCT a) FROM t GROUP BY b", ddl, SAME);
    lite.expect("SELECT b, AVG(a) FROM t GROUP BY b", "SELECT b, SUM(a) / COUNT(a) FROM t GROUP BY b", ddl, DIFFER);
    lite.expect(
        "SELECT COUNT(*) FROM (SELECT AVG(a) AS m, CAST(SUM(a) AS REAL) / COUNT(a) AS n FROM t GROUP BY b) WHERE m <> n OR (m IS NULL) <> (n IS NULL)",
        none,
        ddl,
        SAME,
    );

    // The values themselves, on one row.
    let db = rusqlite::Connection::open_in_memory().expect("a database in memory");
    let text = |sql: &str| -> String {
        db.query_row(&format!("SELECT {sql}"), [], |row| {
            row.get::<_, rusqlite::types::Value>(0).map(|v| match v {
                rusqlite::types::Value::Null => "NULL".to_string(),
                rusqlite::types::Value::Integer(i) => i.to_string(),
                rusqlite::types::Value::Real(r) => format!("{r:?}"),
                rusqlite::types::Value::Text(t) => t,
                rusqlite::types::Value::Blob(_) => "a blob".to_string(),
            })
        })
        .unwrap_or_else(|e| format!("error: {e}"))
    };
    for (sql, want) in [
        ("7 / 2", "3"),
        ("-7 / 2", "-3"),
        ("-7 % 2", "-1"),
        ("7 % -2", "1"),
        ("7 / 0", "NULL"),
        ("7 % 0", "NULL"),
        ("7.0 / 0", "NULL"),
        ("7 / 2.0", "3.5"),
        ("CAST(7 AS REAL) / 2", "3.5"),
        ("7.5 % 2", "1.0"),
        ("9223372036854775807 + 1", "9.223372036854776e18"),
        ("typeof(9223372036854775807 + 1)", "real"),
        ("-9223372036854775807 - 2 = -9223372036854775807 - 1", "1"),
        ("(-9223372036854775807 - 2) + 1 = (-9223372036854775807 - 1) + 1", "0"),
        ("(-9223372036854775807 - 1) / -1", "9.223372036854776e18"),
        ("(-9223372036854775807 - 1) % -1", "0"),
        ("CAST(9.9 AS INTEGER)", "9"),
        ("CAST(-9.9 AS INTEGER)", "-9"),
        ("CAST(1e30 AS INTEGER)", "9223372036854775807"),
        ("ROUND(2.5)", "3.0"),
        ("ROUND(-2.5)", "-3.0"),
        ("ROUND(7)", "7.0"),
        ("ROUND(2.345, 2)", "2.35"),
        ("ABS(-7)", "7"),
        ("ABS(-7.5)", "7.5"),
        ("(3 > 2) + (2 > 3)", "1"),
        ("typeof(3 > 2)", "integer"),
        ("(NULL > 2) IS NULL", "1"),
        ("AVG(a) FROM (SELECT 1 AS a UNION ALL SELECT 2)", "1.5"),
        ("typeof(AVG(a)) FROM (SELECT 2 AS a UNION ALL SELECT 2)", "real"),
    ] {
        assert_eq!(text(sql), want, "{sql}");
    }
    // What SQLite fails on, where the plan's operation is defined: no proof says anything of a
    // database on which a query fails.
    for sql in ["ABS(-9223372036854775807 - 1)", "SUM(a) FROM (SELECT 9223372036854775807 AS a UNION ALL SELECT 1)"] {
        assert!(text(sql).contains("integer overflow"), "{sql}: {}", text(sql));
    }
    // An average does not fail there: past 64 bits SQLite adds the integers as floats.
    assert_eq!(text("AVG(a) FROM (SELECT 9223372036854775807 AS a UNION ALL SELECT 1)"), "4.611686018427388e18");
}

/// What the frontend's dialect reads of strings, asked of SQLite: `LIKE` as the match of the value
/// and the pattern in lower case, `LOWER` and `UPPER` as maps of the ASCII letters, `SUBSTR` from
/// places that are not negative as PostgreSQL's `SUBSTRING`, and each function of strings as NULL
/// of a NULL argument and of nothing else.
#[test]
fn sqlite_reads_strings_as_the_frontends_dialect_does() {
    let lite = Lite::open();
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, s TEXT, u TEXT, a INTEGER, b INTEGER, d DATE)";
    let none = "SELECT COUNT(*) FROM t WHERE id <> id";
    let never = |failing: &str| lite.expect(&format!("SELECT COUNT(*) FROM t WHERE {failing}"), none, ddl, SAME);
    let sometimes = |holding: &str| lite.expect(&format!("SELECT COUNT(*) FROM t WHERE {holding}"), none, ddl, DIFFER);

    // `LIKE` is the match of the two in lower case that tells `a` from `A`, which SQLite has as
    // `GLOB`, with `*` for `%` and `?` for `_`. And `LIKE` itself does not tell them apart.
    for pattern in ["a%", "%A%", "_b", "%", "", "A_c%", "ab", "%B", "_", "%a%B%", "1%"] {
        let glob = pattern.to_ascii_lowercase().replace('%', "*").replace('_', "?");
        never(&format!("(s LIKE '{pattern}') IS NOT (LOWER(s) GLOB '{glob}')"));
        never(&format!("(s LIKE '{pattern}') IS NOT (s LIKE '{}')", pattern.to_ascii_lowercase()));
        never(&format!("(s LIKE '{pattern}') IS NOT (UPPER(s) LIKE '{}')", pattern.to_ascii_uppercase()));
        never(&format!("(s LIKE '{pattern}' IS NULL) <> (s IS NULL) OR typeof(s LIKE '{pattern}') NOT IN ('integer', 'null')"));
    }
    sometimes("s LIKE 'a%' AND NOT s GLOB 'a*'");
    sometimes("s LIKE 'ab' AND s <> 'ab'");
    // A column declared a date holds a string, matched like any other.
    never("(d LIKE '2%') IS NOT (LOWER(d) GLOB '2*')");

    // `LOWER` and `UPPER` map the ASCII letters and nothing else, so the last one applied decides.
    never("LOWER(LOWER(s)) <> LOWER(s) OR LOWER(UPPER(s)) <> LOWER(s) OR UPPER(UPPER(s)) <> UPPER(s) OR UPPER(LOWER(s)) <> UPPER(s)");
    never("LENGTH(LOWER(s)) <> LENGTH(s) OR LENGTH(UPPER(s)) <> LENGTH(s)");
    sometimes("LOWER(s) <> s");
    sometimes("UPPER(s) <> s");

    // NULL of a NULL argument, and of no other.
    never("(LOWER(s) IS NULL) <> (s IS NULL) OR (UPPER(s) IS NULL) <> (s IS NULL) OR (LENGTH(s) IS NULL) <> (s IS NULL)");
    never("(TRIM(s) IS NULL) <> (s IS NULL) OR (LTRIM(s) IS NULL) <> (s IS NULL) OR (RTRIM(s) IS NULL) <> (s IS NULL)");
    never("(LTRIM(s, u) IS NULL) <> (s IS NULL OR u IS NULL) OR (RTRIM(s, u) IS NULL) <> (s IS NULL OR u IS NULL)");
    never("(TRIM(s, u) IS NULL) <> (s IS NULL OR u IS NULL) OR TRIM(s, u) <> LTRIM(RTRIM(s, u), u)");
    never("(INSTR(s, u) IS NULL) <> (s IS NULL OR u IS NULL) OR (s || u IS NULL) <> (s IS NULL OR u IS NULL)");
    // `REPLACE` is not such a function: of an empty string to look for it is the value, whatever
    // is to be put for it.
    never("(REPLACE(s, u, d) IS NULL) <> (s IS NULL OR u IS NULL OR (d IS NULL AND u <> ''))");
    sometimes("REPLACE(s, u, d) IS NOT NULL AND d IS NULL");
    never("(SUBSTR(s, a) IS NULL) <> (s IS NULL OR a IS NULL) OR (SUBSTR(s, a, b) IS NULL) <> (s IS NULL OR a IS NULL OR b IS NULL)");
    never("(SUBSTR(s, a + b) IS NULL) <> (s IS NULL OR a IS NULL OR b IS NULL)");
    // And of the kind the plan gives each.
    never("typeof(LENGTH(s)) NOT IN ('integer', 'null') OR typeof(INSTR(s, u)) NOT IN ('integer', 'null')");
    never(
        "typeof(LOWER(s)) NOT IN ('text', 'null') OR typeof(SUBSTR(s, a, b)) NOT IN ('text', 'null') \
         OR typeof(REPLACE(s, u, d)) NOT IN ('text', 'null') OR typeof(TRIM(s)) NOT IN ('text', 'null') \
         OR typeof(s || u) NOT IN ('text', 'null') OR typeof(SUBSTR(d, 1, 4)) NOT IN ('text', 'null')",
    );

    // A cast of a string to a number is one of that kind, and NULL of a NULL alone.
    never("typeof(CAST(s AS INTEGER)) NOT IN ('integer', 'null') OR (CAST(s AS INTEGER) IS NULL) <> (s IS NULL)");
    never("typeof(CAST(s AS REAL)) NOT IN ('real', 'null') OR (CAST(s AS REAL) IS NULL) <> (s IS NULL)");
    never("typeof(CAST(d AS INTEGER)) NOT IN ('integer', 'null') OR typeof(CAST(SUBSTR(d, 1, 4) AS REAL)) NOT IN ('real', 'null')");

    // `||` joins: the characters of the one, then of the other, grouped either way.
    never("LENGTH(s || u) <> LENGTH(s) + LENGTH(u) OR SUBSTR(s || u, 1, LENGTH(s)) <> s OR (s || u) || d <> s || (u || d)");
    never("s || '' <> s OR '' || s <> s");

    // `SUBSTR` reads the integer of a whole number: a float past 64 bits is the end of them, and
    // the float of the least integer is the least integer.
    never("SUBSTR(s, a + b) <> SUBSTR(s, CAST(a + b AS INTEGER)) OR SUBSTR(s, 1, a - b) <> SUBSTR(s, 1, CAST(a - b AS INTEGER))");
    never("SUBSTR(s, a * b, a - b) <> SUBSTR(s, CAST(a * b AS INTEGER), CAST(a - b AS INTEGER))");
    sometimes("typeof(a + b) = 'real' AND SUBSTR(s, a + b) IS NOT NULL");
    // The length of what a string holds bounds what is cut of it, and a place is counted in
    // characters, from 1.
    never("LENGTH(SUBSTR(s, a, b)) > LENGTH(s) OR LENGTH(SUBSTR(s, a)) > LENGTH(s)");
    never("SUBSTR(s, 1) <> s OR SUBSTR(s, 0) <> s OR SUBSTR(s, 1, LENGTH(s)) <> s OR SUBSTR(s, 0, 1) <> ''");
    never("INSTR(s, u) < 0 OR INSTR(s, u) > LENGTH(s) OR (u = '' AND INSTR(s, u) <> 1) OR INSTR(s, s) <> 1");
    never("INSTR(s, u) > 0 AND SUBSTR(s, INSTR(s, u), LENGTH(u)) <> u");
    never("REPLACE(s, '', u) <> s OR REPLACE(s, u, u) <> s");

    // The values themselves, on one row.
    let db = rusqlite::Connection::open_in_memory().expect("a database in memory");
    let text = |sql: &str| -> String {
        db.query_row(&format!("SELECT {sql}"), [], |row| {
            row.get::<_, rusqlite::types::Value>(0).map(|v| match v {
                rusqlite::types::Value::Null => "NULL".to_string(),
                rusqlite::types::Value::Integer(i) => i.to_string(),
                rusqlite::types::Value::Real(r) => format!("{r:?}"),
                rusqlite::types::Value::Text(t) => format!("'{t}'"),
                rusqlite::types::Value::Blob(_) => "a blob".to_string(),
            })
        })
        .unwrap_or_else(|e| format!("error: {e}"))
    };
    for (sql, want) in [
        // LIKE: ASCII letters alone lose their case, `_` is one character and `%` any run of them,
        // and a backslash is itself.
        ("'ABC' LIKE 'abc'", "1"),
        ("'HÉLLO' LIKE 'héllo'", "0"),
        ("'HéLLO' LIKE 'héllo'", "1"),
        ("'héllo' LIKE 'h_llo'", "1"),
        ("'héllo' LIKE 'h__llo'", "0"),
        ("'a%b' LIKE 'a\\%b'", "0"),
        ("'a\\%b' LIKE 'a\\%b'", "1"),
        ("'' LIKE ''", "1"),
        ("'' LIKE '%'", "1"),
        ("'a' LIKE ''", "0"),
        ("NULL LIKE 'a'", "NULL"),
        ("'a' LIKE NULL", "NULL"),
        // Of a number it matches the text.
        ("12 LIKE '1%'", "1"),
        ("12.0 LIKE '12'", "0"),
        // LIKE ranks with `=`, from the left, and below `||`.
        ("'a' LIKE 'a' = 1", "1"),
        ("'1' LIKE ('a' = 1)", "0"),
        ("'ab' LIKE 'a' || '%'", "1"),
        // LOWER and UPPER.
        ("LOWER('ÀBC')", "'Àbc'"),
        ("UPPER('àbc')", "'àBC'"),
        ("LOWER(12)", "'12'"),
        // SUBSTR, from a place that is not negative as PostgreSQL's SUBSTRING.
        ("SUBSTR('hello', 2, 3)", "'ell'"),
        ("SUBSTRING('hello', 2, 3)", "'ell'"),
        ("SUBSTR('hello', 0, 2)", "'h'"),
        ("SUBSTR('hello', 0)", "'hello'"),
        ("SUBSTR('hello', 4, 9)", "'lo'"),
        ("SUBSTR('hello', 9)", "''"),
        ("SUBSTR('hello', 2, 0)", "''"),
        ("SUBSTR('héllo', 2, 2)", "'él'"),
        // And from one that is.
        ("SUBSTR('hello', -2)", "'lo'"),
        ("SUBSTR('hello', -9, 6)", "'he'"),
        ("SUBSTR('hello', 4, -2)", "'el'"),
        ("SUBSTR('hello', 2.9)", "'ello'"),
        ("SUBSTR('hello', '2')", "'ello'"),
        ("SUBSTR(12345, 2, 2)", "'23'"),
        // A cast of a string: the number it begins with, past its blanks, and 0 of none.
        ("CAST('12abc' AS INTEGER)", "12"),
        ("CAST(' 12' AS INTEGER)", "12"),
        ("CAST('abc' AS INTEGER)", "0"),
        ("CAST('' AS INTEGER)", "0"),
        ("CAST('1.9' AS INTEGER)", "1"),
        ("CAST('1e3' AS INTEGER)", "1"),
        ("CAST('9999999999999999999' AS INTEGER)", "9223372036854775807"),
        ("CAST('1.9' AS INTEGER) <> CAST('1.9' AS REAL)", "1"),
        ("CAST('1.5x' AS REAL)", "1.5"),
        ("CAST('1e3' AS REAL)", "1000.0"),
        ("CAST('abc' AS REAL)", "0.0"),
        ("typeof(CAST('7' AS REAL))", "'real'"),
        // In arithmetic the same string is an integer or a float, by what it spells.
        ("typeof('7' + 0)", "'integer'"),
        ("typeof('7.0' + 0)", "'real'"),
        // INSTR, LENGTH, REPLACE, TRIM.
        ("INSTR('abcabc', 'bc')", "2"),
        ("INSTR('abc', 'C')", "0"),
        ("INSTR('héllo', 'l')", "3"),
        ("INSTR('abc', '')", "1"),
        ("LENGTH('héllo')", "5"),
        ("LENGTH('')", "0"),
        ("LENGTH(1.0)", "3"),
        ("REPLACE('aaa', 'aa', 'b')", "'ba'"),
        ("REPLACE('abc', 'B', 'x')", "'abc'"),
        ("REPLACE('abc', '', 'x')", "'abc'"),
        ("REPLACE('abc', '', NULL)", "'abc'"),
        ("REPLACE('abc', 'b', NULL)", "NULL"),
        ("TRIM('  a b  ')", "'a b'"),
        ("LTRIM('  a b  ')", "'a b  '"),
        ("RTRIM('  a b  ')", "'  a b'"),
        ("TRIM(char(9) || 'a' || char(9))", "'\ta\t'"),
        ("LTRIM('xyxaxy', 'xy')", "'axy'"),
        ("RTRIM('xyxaxy', 'xy')", "'xyxa'"),
        ("TRIM('xyxaxy', 'xy')", "'a'"),
        ("SUBSTR('abc', -0)", "'abc'"),
        // `||` joins the text of any two values, and binds before `*`.
        ("'a' || 'b'", "'ab'"),
        ("'a' || NULL", "NULL"),
        ("1 || 2", "'12'"),
        ("1.0 || 'x'", "'1.0x'"),
        ("2 * 3 || 4", "68"),
        ("'a' || 1 * 2", "0"),
        ("1 + 2 || 3", "24"),
        ("-1 || 2", "'-12'"),
    ] {
        assert_eq!(text(sql), want, "{sql}");
    }
    // What SQLite does not have: the parser's other forms of TRIM and SUBSTRING.
    for sql in [
        "TRIM(BOTH 'x' FROM 'xax')",
        "TRIM('a', 'b', 'c')",
        "SUBSTRING('abc' FROM 2)",
        "SUBSTR('abc', 1 FOR 2)",
        "SUBSTR('abc')",
        "'a' ILIKE 'A'",
    ] {
        assert!(text(sql).starts_with("error:"), "{sql}: {}", text(sql));
    }

    // And PostgreSQL's SUBSTRING and LIKE, which is what the plan says: of the same strings, from
    // the same places, they are SQLite's, the match over the two in lower case.
    if let Some((_, mut client)) = postgres() {
        let mut asked = |sql: &str| -> String {
            let row = client.query_one(&format!("SELECT ({sql})::text"), &[]).unwrap_or_else(|e| panic!("{sql}: {e}"));
            row.get::<_, Option<String>>(0).map_or("NULL".to_string(), |t| format!("'{t}'"))
        };
        for s in ["", "a", "hello", "héllo wörld", "2012-07-04 10:00:00"] {
            for from in 0..8 {
                assert_eq!(text(&format!("SUBSTR('{s}', {from})")), asked(&format!("SUBSTRING('{s}', {from})")), "{s} from {from}");
                for length in 0..8 {
                    let (lite, pg) = (format!("SUBSTR('{s}', {from}, {length})"), format!("SUBSTRING('{s}', {from}, {length})"));
                    assert_eq!(text(&lite), asked(&pg), "{lite}");
                }
            }
        }
        for s in ["", "a", "A", "ab", "Ab", "aB", "abc", "a_c", "ABC%", "héllo", "HÉLLO", "ba", "b"] {
            for pattern in ["", "a", "A%", "%b", "_", "__", "a_c", "%", "%B%", "h_llo", "H%O", "é", "_É%"] {
                let lite = text(&format!("'{s}' LIKE '{pattern}'"));
                let (low, folded) = (s.to_ascii_lowercase(), pattern.to_ascii_lowercase());
                let pg = asked(&format!("CASE WHEN '{low}' LIKE '{folded}' THEN 1 ELSE 0 END"));
                assert_eq!(format!("'{lite}'"), pg, "'{s}' LIKE '{pattern}'");
            }
        }
    }
}

/// What the frontend's dialect reads of dates, asked of SQLite: each date and time function as a
/// string, or a float of `JULIANDAY`, that is NULL of a NULL argument; `DATE`, `TIME` and
/// `DATETIME` of a time value alone as `STRFTIME` under the format each writes; and `STRFTIME`
/// under a format that writes digits alone as the integer the digits spell, to arithmetic.
#[test]
fn sqlite_reads_dates_as_the_frontends_dialect_does() {
    let lite = Lite::open();
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, d DATE, ts DATETIME, s TEXT, u TEXT)";
    let none = "SELECT COUNT(*) FROM t WHERE id <> id";
    let never = |failing: &str| lite.expect(&format!("SELECT COUNT(*) FROM t WHERE {failing}"), none, ddl, SAME);
    let sometimes = |holding: &str| lite.expect(&format!("SELECT COUNT(*) FROM t WHERE {holding}"), none, ddl, DIFFER);

    // Of a time value alone, `DATE` is `STRFTIME` under a format, of any string. `TIME` and
    // `DATETIME` are so of the strings the rows hold here, and not of the time value `subsec`
    // (below, on one row: it is the clock, which no row here reads).
    for x in ["d", "ts", "s"] {
        never(&format!("DATE({x}) IS NOT STRFTIME('%Y-%m-%d', {x})"));
    }
    // Each is a string, and `JULIANDAY` a float, or NULL. The modifiers written out here are
    // among the strings the rows hold.
    never(
        "typeof(STRFTIME('%Y', d)) NOT IN ('text', 'null') OR typeof(DATE(ts, s)) NOT IN ('text', 'null') \
         OR typeof(TIME(ts, '+1 hour')) NOT IN ('text', 'null') OR typeof(DATETIME(d, u, 'start of month')) NOT IN ('text', 'null') \
         OR typeof(STRFTIME(s, ts, u)) NOT IN ('text', 'null') OR typeof(DATE(s, '-1 year')) NOT IN ('text', 'null')",
    );
    never(
        "typeof(JULIANDAY(d)) NOT IN ('real', 'null') OR typeof(JULIANDAY(ts, s)) NOT IN ('real', 'null') \
         OR typeof(JULIANDAY(s)) NOT IN ('real', 'null') OR typeof(JULIANDAY(ts, '+1 day', 'weekday 0')) NOT IN ('real', 'null')",
    );
    // NULL of a NULL argument, in any place.
    never("d IS NULL AND (STRFTIME('%Y', d) IS NOT NULL OR DATE(d) IS NOT NULL OR JULIANDAY(d, '+1 day') IS NOT NULL)");
    never(
        "s IS NULL AND (DATE(d, s) IS NOT NULL OR STRFTIME(s, d) IS NOT NULL OR JULIANDAY(ts, s) IS NOT NULL \
         OR TIME(ts, '+1 hour', s) IS NOT NULL OR DATETIME(s) IS NOT NULL)",
    );
    // And of other strings as well: no date, no modifier.
    sometimes("s IS NOT NULL AND DATE(s) IS NULL");
    sometimes("d IS NOT NULL AND s IS NOT NULL AND DATE(d, s) IS NULL");
    sometimes("STRFTIME('%Y', d) IS NOT NULL");
    sometimes("DATE(d, '+1 day') <> DATE(d)");

    // Under a format that writes digits alone, arithmetic reads the integer the string spells,
    // which is the cast of the string to an integer.
    for format in ["%Y", "%m", "%d", "%H", "%M", "%S", "%j", "%W", "%w"] {
        for x in ["d", "ts", "s", "ts, '+1 month'"] {
            let e = format!("STRFTIME('{format}', {x})");
            let i = format!("CAST({e} AS INTEGER)");
            never(&format!(
                "typeof({e} + 0) NOT IN ('integer', 'null') OR {e} + 0 IS NOT {i} OR {e} - 7 IS NOT {i} - 7 \
                 OR 7 - {e} IS NOT 7 - {i} OR {e} * 3 IS NOT {i} * 3 OR {e} / 3 IS NOT {i} / 3 OR 100 / {e} IS NOT 100 / {i} \
                 OR {e} % 3 IS NOT {i} % 3 OR -{e} IS NOT -{i} OR {e} * 1.5 IS NOT {i} * 1.5 OR 1.5 - {e} IS NOT 1.5 - {i}"
            ));
        }
        let (a, b) = (format!("STRFTIME('{format}', ts)"), format!("STRFTIME('{format}', d)"));
        let (x, y) = (format!("CAST({a} AS INTEGER)"), format!("CAST({b} AS INTEGER)"));
        never(&format!(
            "{a} - {b} IS NOT {x} - {y} OR {a} + {b} IS NOT {x} + {y} OR {a} * {b} IS NOT {x} * {y} OR {a} / {b} IS NOT {x} / {y} \
             OR {a} % {b} IS NOT {x} % {y} OR typeof({a} - {b}) NOT IN ('integer', 'null')"
        ));
    }
    sometimes("STRFTIME('%Y', ts) - STRFTIME('%Y', d) <> 0");
    // Under the modifier `subsec`, which a column may hold, `%s` writes the seconds with their
    // fraction, a float to arithmetic; the nine formats write the digits they wrote.
    for format in ["%Y", "%m", "%d", "%H", "%M", "%S", "%j", "%W", "%w"] {
        let e = format!("STRFTIME('{format}', ts, s)");
        never(&format!(
            "s = 'subsec' AND (typeof({e} + 0) NOT IN ('integer', 'null') OR {e} + 0 IS NOT CAST({e} AS INTEGER) \
             OR {e} IS NOT STRFTIME('{format}', ts))"
        ));
    }
    sometimes("s = 'subsec' AND typeof(STRFTIME('%s', ts, s) + 0) = 'real'");
    never("s = 'subsec' AND typeof(STRFTIME('%s', ts, s) + 0) = 'integer'");

    // The values themselves, on one row.
    let db = rusqlite::Connection::open_in_memory().expect("a database in memory");
    let text = |sql: &str| -> String {
        db.query_row(&format!("SELECT {sql}"), [], |row| {
            row.get::<_, rusqlite::types::Value>(0).map(|v| match v {
                rusqlite::types::Value::Null => "NULL".to_string(),
                rusqlite::types::Value::Integer(i) => i.to_string(),
                rusqlite::types::Value::Real(r) => format!("{r:?}"),
                rusqlite::types::Value::Text(t) => format!("'{t}'"),
                rusqlite::types::Value::Blob(_) => "a blob".to_string(),
            })
        })
        .unwrap_or_else(|e| format!("error: {e}"))
    };
    for (sql, want) in [
        ("STRFTIME('%Y', '2014-03-05')", "'2014'"),
        ("DATE('2014-03-05 10:11:12')", "'2014-03-05'"),
        ("TIME('2014-03-05 10:11:12')", "'10:11:12'"),
        ("TIME('2014-03-05')", "'00:00:00'"),
        ("DATETIME('2014-03-05')", "'2014-03-05 00:00:00'"),
        ("JULIANDAY('2014-03-05')", "2456721.5"),
        ("JULIANDAY('2014-03-05 12:00:00')", "2456722.0"),
        ("DATE('2014-03-05', '+1 month', '-1 day')", "'2014-04-04'"),
        // NULL of a NULL, of a string that is no time value, of a modifier and of a format that
        // are none, and past the last year.
        ("STRFTIME('%Y', NULL)", "NULL"),
        ("STRFTIME(NULL, '2014-03-05')", "NULL"),
        ("STRFTIME('%Y', 'abc')", "NULL"),
        ("DATE('2014-03-05', 'bogus')", "NULL"),
        ("STRFTIME('%q', '2014-03-05')", "NULL"),
        ("DATE('9999-12-31', '+1 day')", "NULL"),
        // A string of digits is its integer to arithmetic, with its sign.
        ("STRFTIME('%Y', '2014-03-05') - STRFTIME('%Y', '2010-01-01')", "4"),
        ("typeof(STRFTIME('%Y', '2014-03-05') - STRFTIME('%Y', '2010-01-01'))", "'integer'"),
        ("STRFTIME('%m', '2014-03-05') + 1", "4"),
        ("STRFTIME('%d', '2014-03-05') * 1.5", "7.5"),
        ("STRFTIME('%j', '2014-03-05') / 7", "9"),
        ("STRFTIME('%s', '2014-03-05 10:11:12.345', 'subsec')", "'1394014272.345'"),
        ("STRFTIME('%s', '2014-03-05 10:11:13', 'subsec') / 7", "199144896.14285713"),
        ("STRFTIME('%S', '2014-03-05 10:11:12.345', 'subsec')", "'12'"),
        // In the place of a time value, `subsec` is the present moment with its fraction: `TIME`
        // and `DATETIME` write the fraction and `STRFTIME` under their formats does not, `%s`
        // writes it, and `DATE` and the nine formats write what they write of any moment.
        ("length(TIME('subsec'))", "12"),
        ("length(STRFTIME('%H:%M:%S', 'subsec'))", "8"),
        ("length(DATETIME('SubSecond'))", "23"),
        ("length(STRFTIME('%Y-%m-%d %H:%M:%S', 'subsec'))", "19"),
        ("typeof(STRFTIME('%s', 'subsec') + 0)", "'real'"),
        ("DATE('subsec') IS STRFTIME('%Y-%m-%d', 'subsec')", "1"),
        ("typeof(STRFTIME('%Y', 'subsec') + 0) || typeof(STRFTIME('%S', 'subsec') + 0) || typeof(STRFTIME('%j', 'subsec') + 0)", "'integerintegerinteger'"),
        ("STRFTIME('%Y', '-4713-11-24 12:00:00')", "'-4713'"),
        ("STRFTIME('%Y', '-4713-11-24 12:00:00') + 1", "-4712"),
        // To `ABS` and `ROUND` it is a float, and to `||` the string.
        ("typeof(ABS(STRFTIME('%Y', '2014-03-05')))", "'real'"),
        ("typeof(ROUND(STRFTIME('%Y', '2014-03-05')))", "'real'"),
        ("STRFTIME('%m', '2014-03-05') || 1", "'031'"),
        // The day of the Julian calendar is written with a fraction, or without one at noon.
        ("STRFTIME('%J', '2014-03-05')", "'2456721.5'"),
        ("STRFTIME('%J', '2014-03-05 12:00:00')", "'2456722'"),
        ("typeof(STRFTIME('%J', '2014-03-05') + 0)", "'real'"),
        ("typeof(STRFTIME('%J', '2014-03-05 12:00:00') + 0)", "'integer'"),
        // Under `subsec` two of the three write the fraction of a second, and the format does not.
        ("DATETIME('2014-03-05 10:11:12.345', 'subsec')", "'2014-03-05 10:11:12.345'"),
        ("TIME('2014-03-05 10:11:12.345', 'subsec')", "'10:11:12.345'"),
        ("STRFTIME('%Y-%m-%d %H:%M:%S', '2014-03-05 10:11:12.345', 'subsec')", "'2014-03-05 10:11:12'"),
        // Against a number a string is a string, after every number.
        ("STRFTIME('%Y', '2014-03-05') > 2010", "1"),
        ("STRFTIME('%Y', '2014-03-05') < 9999", "0"),
        ("STRFTIME('%Y', '2014-03-05') = 2014", "0"),
        ("STRFTIME('%Y', '2014-03-05') = '2014'", "1"),
        // A number is a day of the Julian calendar, and so is a string that spells one.
        ("STRFTIME('%Y', 2456722)", "'2014'"),
        ("STRFTIME('%Y', '2456722')", "'2014'"),
        ("DATE(2456722.5)", "'2014-03-06'"),
        ("DATE(0)", "'-4713-11-24'"),
        // The clock, in any case of the letters.
        ("STRFTIME('%Y', 'NOW') = STRFTIME('%Y', 'now')", "1"),
        ("DATE() = DATE('now')", "1"),
    ] {
        assert_eq!(text(sql), want, "{sql}");
    }
    // What SQLite does not have: a date written after the name of its type.
    assert!(text("DATE '2014-03-05'").starts_with("error:"), "{}", text("DATE '2014-03-05'"));
}

/// What the frontend's dialect makes of a comparison of two kinds, asked of SQLite over typed
/// rows: the comparison of one kind it writes in its place, and why it refuses the rest.
#[test]
fn sqlite_compares_two_kinds_as_the_frontends_dialect_does() {
    let lite = Lite::open();
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, i INTEGER, f REAL, s TEXT, u TEXT, d DATE, ts DATETIME)";
    let none = "SELECT COUNT(*) FROM t WHERE id <> id";
    let never = |failing: &str| lite.expect(&format!("SELECT COUNT(*) FROM t WHERE {failing}"), none, ddl, SAME);
    let sometimes = |holding: &str| lite.expect(&format!("SELECT COUNT(*) FROM t WHERE {holding}"), none, ddl, DIFFER);
    // The comparison `read` is the comparison `written`, NULL where it is and in no other row.
    let is = |read: &str, written: &str| never(&format!("({read}) IS NOT ({written})"));

    // A column of strings and a number written out: the text SQLite writes the number as.
    is("s = 1", "s = '1'");
    is("s <> 007", "s <> '7'");
    is("s < -1", "s < '-1'");
    is("1 = s", "'1' = s");
    is("s = 1.5", "s = '1.5'");
    is("s >= 2.50", "s >= '2.5'");
    is("s = 100.0", "s = '100.0'");
    sometimes("s = 1");
    sometimes("s = 1.5");
    // A column of numbers and a string written out: the number the string spells.
    is("i = '1'", "i = 1");
    is("i = ' 7 '", "i = 7");
    is("i = '+7'", "i = 7");
    is("i = '-7'", "i = -7");
    is("i = '2.0'", "i = 2");
    is("f = '1.5'", "f = 1.5");
    is("f < '1'", "f < 1.0");
    is("f >= ' 10.50'", "f >= 10.5");
    sometimes("i = '1'");
    sometimes("f = '1.5'");
    // An integer and a number with a fraction: the whole number next to it, and never equal.
    is("i > '2.5'", "i > 2");
    is("i >= '2.5'", "i > 2");
    is("i < '2.5'", "i < 3");
    is("i <= '-2.5'", "i < -2");
    is("i > 2.5", "i > 2");
    is("i = 2.0", "i = 2");
    is("i = '1.5'", "i <> i");
    is("i <> '1.5'", "i = i");
    is("i = 2.5", "i <> i");
    // `IN` over a list, `BETWEEN` and the `CASE` of a value compare as `=` and `<=` do.
    is("i IN (1, '2')", "i = 1 OR i = 2");
    is("s IN (1, 'b')", "s = '1' OR s = 'b'");
    is("i BETWEEN '1' AND 2", "i >= 1 AND i <= 2");
    is("CASE s WHEN 1 THEN 1 ELSE 0 END", "CASE WHEN s = '1' THEN 1 ELSE 0 END");
    is("CASE i WHEN '1' THEN 1 ELSE 0 END", "CASE WHEN i = 1 THEN 1 ELSE 0 END");

    // A string that spells no number stays one beside a column of numbers, above every number.
    is("i = 'abc'", "i <> i");
    is("i <> 'abc'", "i = i");
    is("i < 'abc'", "i = i");
    is("i > ''", "i <> i");
    is("i = '0x10'", "i <> i");
    is("f >= '1,5'", "f <> f");
    // A value that is computed has no affinity to convert the other side by.
    is("SUBSTR(s, 1, 4) = 2014", "SUBSTR(s, 1, 4) <> SUBSTR(s, 1, 4)");
    is("STRFTIME('%Y', d) > 2010", "STRFTIME('%Y', d) = STRFTIME('%Y', d)");
    is("i + 0 = '1'", "i + 0 <> i + 0");
    is("LENGTH(s) = u || ''", "LENGTH(s) <> LENGTH(s) OR u || '' <> u || ''");
    is("LENGTH(s) < u || ''", "LENGTH(s) = LENGTH(s) AND u || '' = u || ''");
    // A column declared a date holds a string that spells no number: it is above every number,
    // and a string that spells one is a number beside it.
    is("d = 2020", "d <> d");
    is("d > 2020", "d = d");
    is("d > i", "i = i AND d = d");
    is("ts >= '2020'", "ts = ts");
    is("d < '2020'", "d <> d");
    is("d > '1e3'", "d = d");
    is("d BETWEEN '2020' AND '2021'", "d = d AND d <> d");
    // `=` of a date column and a string is of the two strings, and so is an order where the date
    // is computed or the string is written out and spells no number. `x || ''` is the string `x`
    // with no affinity, which SQLite converts nothing by.
    is("d = s", "d || '' = s || ''");
    is("d <> '2020'", "d || '' <> '2020'");
    is("d = '2020-01-01'", "d || '' = '2020-01-01'");
    is("d < '2020-01-01'", "d || '' < '2020-01-01'");
    is("ts >= '2019-06-01 00:00:00'", "ts || '' >= '2019-06-01 00:00:00'");
    is("COALESCE(d, d) < s", "d || '' < s || ''");
    is("d = STRFTIME('%Y', d)", "d || '' = STRFTIME('%Y', d)");
    sometimes("d = '2020-01-01'");

    // What the dialect refuses, since the rows decide it. A column of numbers and a string that
    // is read: the number it spells in one row, a string in the next.
    sometimes("i = 7 AND s = '7' AND i = s");
    sometimes("i = 7 AND s = '7.0' AND i = s");
    sometimes("i = 7 AND s = 'abc' AND i < s");
    // A column of strings and a number that is computed: the text SQLite writes the number as.
    sometimes("i = 7 AND s = '7' AND i + 0 = s");
    never("i + 0 = s || ''");
    // An order of a date column and a string that is read.
    sometimes("s = '7' AND (d < s) IS NOT (d || '' < s || '')");
    // What the plan does not tell a column from. A product has no affinity and a `CAST` has that
    // of its type, where the reader holds the operand itself; a member of an `IN` list has none,
    // where the column it is has one; a string as a condition is the number it begins with; and
    // the first row of a sorted column has the affinity of the column, where `MAX` has none.
    sometimes("f = 1.5 AND (f * 1.0 = '1.5') IS NOT (f = '1.5')");
    sometimes("s = '05' AND (s = CAST(5 AS INTEGER)) IS NOT (s = 5)");
    sometimes("i = 1 AND ('1' IN (i)) IS NOT ('1' = i)");
    sometimes("s = 'abc' AND s <> 0 AND NOT s");
    lite.expect(
        "SELECT COUNT(*) FROM t WHERE '5' = (SELECT x.i FROM t AS x WHERE x.i <= 5 ORDER BY x.i DESC LIMIT 1)",
        "SELECT COUNT(*) FROM t WHERE '5' = (SELECT MAX(x.i) FROM t AS x WHERE x.i <= 5)",
        ddl,
        DIFFER,
    );
    // A column of a derived table has the affinity of what it is there, none of a value that
    // is computed or written out, and a cast of it to REAL has that of a float.
    lite.expect(
        "SELECT COUNT(*) FROM (SELECT 2.5 AS g FROM t) AS x WHERE CAST(x.g AS REAL) = '2.5'",
        "SELECT COUNT(*) FROM (SELECT 2.5 AS g FROM t) AS x WHERE x.g = '2.5'",
        ddl,
        DIFFER,
    );
    lite.expect(
        "SELECT COUNT(*) FROM (SELECT f AS g FROM t) AS x WHERE CAST(x.g AS REAL) = '2.5'",
        "SELECT COUNT(*) FROM (SELECT f AS g FROM t) AS x WHERE x.g = '2.5'",
        ddl,
        SAME,
    );

    // The values themselves, on one row.
    let db = rusqlite::Connection::open_in_memory().expect("a database in memory");
    db.execute_batch(
        "CREATE TABLE n (i INTEGER, f REAL, s TEXT, d DATE); INSERT INTO n VALUES (7, 1.5, '7', '2020-01-01')",
    )
    .expect("one row");
    let text = |sql: &str| -> String {
        db.query_row(&format!("SELECT {sql} FROM n"), [], |row| {
            row.get::<_, rusqlite::types::Value>(0).map(|v| match v {
                rusqlite::types::Value::Null => "NULL".to_string(),
                rusqlite::types::Value::Integer(i) => i.to_string(),
                rusqlite::types::Value::Real(r) => format!("{r:?}"),
                rusqlite::types::Value::Text(t) => format!("'{t}'"),
                rusqlite::types::Value::Blob(_) => "a blob".to_string(),
            })
        })
        .unwrap_or_else(|e| format!("error: {e}"))
    };
    for (sql, want) in [
        // A string is a number where the whole of it spells one, between blanks: a sign, digits
        // with a point or none, an exponent or none.
        ("i = '7'", "1"),
        ("i = ' 7 '", "1"),
        ("i = '\t7\n'", "1"),
        ("i = '+7'", "1"),
        ("i = '7.0'", "1"),
        ("i = '7.'", "1"),
        ("i = '7e0'", "1"),
        ("i = '0.7E1'", "1"),
        ("i = '7x'", "0"),
        ("i = '0x7'", "0"),
        ("i = '7 7'", "0"),
        ("i = '7,0'", "0"),
        ("i = ''", "0"),
        ("i < '7x'", "1"),
        ("i < ''", "1"),
        ("f = '1.5'", "1"),
        ("f = '1.50'", "1"),
        ("f = ' +1.5'", "1"),
        ("f = '15e-1'", "1"),
        ("f = '.15e1'", "1"),
        ("f < '1.5x'", "1"),
        // A number is its text beside a column of strings: an integer its digits, and a float
        // with a point.
        ("s = 7", "1"),
        ("s = 07", "1"),
        ("s = 7.0", "0"),
        ("s < 7.5", "1"),
        ("s > 6", "1"),
        ("s > 10", "1"),
        // With no column on either side nothing is converted, and a number is below a string.
        ("'7' = 7", "0"),
        ("'7' > 7", "1"),
        ("s || '' = 7", "0"),
        ("i + 0 = '7'", "0"),
        ("i + 0 < '7'", "1"),
        // A date is a string that spells no number, above every number.
        ("d > 9999", "1"),
        ("d = 2020", "0"),
        ("d < '9999'", "0"),
        ("d > '9999'", "1"),
        ("d < '9999-'", "1"),
        ("d = '2020-01-01'", "1"),
        // The text SQLite 3.55 writes a float as: its shortest spelling where that is short, and
        // 17 digits for some floats below 0.001 that are written in three.
        ("CAST(1.5 AS TEXT)", "'1.5'"),
        ("CAST(2.50 AS TEXT)", "'2.5'"),
        ("CAST(100.0 AS TEXT)", "'100.0'"),
        ("CAST(0.001 AS TEXT)", "'0.001'"),
        ("CAST(123456789.125 AS TEXT)", "'123456789.125'"),
        ("CAST(999999999999.0 AS TEXT)", "'999999999999.0'"),
        ("CAST(0.000986 AS TEXT)", "'0.0009859999999999999'"),
        ("CAST(0.38572929238135 AS TEXT)", "'0.38572929238135001'"),
        ("'0.000986' = 0.000986 || ''", "0"),
    ] {
        assert_eq!(text(sql), want, "{sql}");
    }
}

/// A column outside the `GROUP BY` is one value in each group where the frontend's dialect reads
/// it (`lower::determined`): equal to a key in every row grouped, held to a value by `WHERE`, or
/// of a table whose key the keys determine. It is some row's among several where the dialect does
/// not: under a `UNIQUE` key that two rows hold NULL in, and beside an integer that several strings
/// spell. A select with no `GROUP BY` has one group, of no row over an empty table, and the column
/// is NULL there, as its `MIN` is.
#[test]
fn sqlite_reads_a_column_outside_the_group_by_as_the_frontends_dialect_does() {
    let ddl = "CREATE TABLE team (id INTEGER PRIMARY KEY, code TEXT UNIQUE, title TEXT NOT NULL, founded DATE); \
               CREATE TABLE staff (id INTEGER PRIMARY KEY, team INTEGER, code TEXT, name TEXT NOT NULL, pay INTEGER)";
    let lite = Lite::open();
    let joined = "FROM staff s JOIN team t ON s.team = t.id";
    let by_code = "FROM staff s JOIN team t ON s.code = t.code";
    for (a, b, want) in [
        // Equal to a key in every row: the one team the key is the row id of.
        (format!("SELECT t.title, COUNT(*) {joined} GROUP BY s.team"), format!("SELECT t.title, COUNT(*) {joined} GROUP BY s.team, t.title"), SAME),
        (format!("SELECT t.title, COUNT(*) {joined} GROUP BY s.team"), format!("SELECT MIN(t.title), COUNT(*) {joined} GROUP BY s.team"), SAME),
        (format!("SELECT t.title, COUNT(*) {joined} GROUP BY s.team"), format!("SELECT MAX(s.name), COUNT(*) {joined} GROUP BY s.team"), DIFFER),
        ("SELECT t.title FROM staff s, team t WHERE s.team = t.id GROUP BY s.team".to_string(), "SELECT title FROM team WHERE id IN (SELECT team FROM staff)".to_string(), SAME),
        // A UNIQUE key that may hold NULL, with the equality that leaves none in it.
        (format!("SELECT t.title, COUNT(*) {by_code} GROUP BY s.code"), format!("SELECT t.title, COUNT(*) {by_code} GROUP BY s.code, t.title"), SAME),
        (format!("SELECT t.id, t.title {by_code} GROUP BY s.code"), format!("SELECT DISTINCT t.id, t.title {by_code}"), SAME),
        ("SELECT code, title, COUNT(*) FROM team WHERE code = 'a' GROUP BY code".to_string(), "SELECT code, title, 1 FROM team WHERE code = 'a'".to_string(), SAME),
        // Without it, the rows that hold NULL there are one group.
        ("SELECT code, COUNT(*) FROM team GROUP BY code".to_string(), "SELECT code, 1 FROM team".to_string(), DIFFER),
        // Held to a value written out.
        (
            "SELECT team, name, COUNT(*) FROM staff WHERE name = 'a' GROUP BY team".to_string(),
            "SELECT team, 'a', COUNT(*) FROM staff WHERE name = 'a' GROUP BY team".to_string(),
            SAME,
        ),
        // A column declared a date is equal to a text column where the two are the same string.
        (
            "SELECT COUNT(*) FROM team t JOIN staff s ON s.code = t.founded WHERE s.code || '' <> t.founded || ''".to_string(),
            "SELECT 0".to_string(),
            SAME,
        ),
        // No GROUP BY: the value where there is a row, NULL where there is none, and a row either
        // way, which a key would not give.
        (
            "SELECT name, COUNT(*) FROM staff WHERE name = 'a'".to_string(),
            "SELECT MIN(name), COUNT(*) FROM staff WHERE name = 'a'".to_string(),
            SAME,
        ),
        ("SELECT name, COUNT(*) FROM staff WHERE name = 'a'".to_string(), "SELECT 'a', COUNT(*) FROM staff WHERE name = 'a'".to_string(), DIFFER),
        (
            "SELECT name, COUNT(*) FROM staff WHERE name = 'a'".to_string(),
            "SELECT name, COUNT(*) FROM staff WHERE name = 'a' GROUP BY name".to_string(),
            DIFFER,
        ),
        (format!("SELECT t.title, s.pay, COUNT(*) {joined} WHERE s.id = 1"), format!("SELECT MIN(t.title), MIN(s.pay), COUNT(*) {joined} WHERE s.id = 1"), SAME),
    ] {
        lite.expect(&a, &b, ddl, want);
    }

    // The rows that say why the rest is not read.
    let db = rusqlite::Connection::open_in_memory().expect("a database in memory");
    db.execute_batch(ddl).expect("the tables");
    db.execute_batch(
        "INSERT INTO team VALUES (1, NULL, 'a', NULL), (2, NULL, 'b', NULL), (3, 'x', 'c', NULL); \
         INSERT INTO staff VALUES (1, 3, '3', 'ann', 1), (2, 3, '3.0', 'bob', 2), (3, 3, ' 3 ', 'cy', 3)",
    )
    .expect("the rows");
    let rows = |sql: &str| -> Vec<String> {
        let mut statement = db.prepare(sql).expect(sql);
        let width = statement.column_count();
        let read = statement.query_map([], |row| {
            let cells: Vec<String> = (0..width)
                .map(|i| match row.get::<_, rusqlite::types::Value>(i) {
                    Ok(rusqlite::types::Value::Null) => "NULL".to_string(),
                    Ok(rusqlite::types::Value::Integer(i)) => i.to_string(),
                    Ok(rusqlite::types::Value::Text(t)) => format!("'{t}'"),
                    other => format!("{other:?}"),
                })
                .collect();
            Ok(cells.join(", "))
        });
        read.expect(sql).map(|row| row.expect(sql)).collect()
    };
    // Two rows with no code are one group of the UNIQUE key, of two titles.
    assert_eq!(rows("SELECT code, COUNT(*), COUNT(DISTINCT title) FROM team GROUP BY code ORDER BY code"), ["NULL, 2, 2", "'x', 1, 1"]);
    // Three strings are equal to the one integer, so the integer does not determine the string.
    assert_eq!(rows("SELECT t.id, COUNT(DISTINCT s.code) FROM staff s JOIN team t ON s.code = t.id GROUP BY t.id"), ["3, 3"]);
    // Over no row: one row, and NULL for the column.
    assert_eq!(rows("SELECT title, COUNT(*) FROM team WHERE code = 'zz'"), ["NULL, 0"]);
    assert_eq!(rows("SELECT title, COUNT(*) FROM team WHERE code = 'zz' GROUP BY code"), [""; 0]);
    assert_eq!(rows("SELECT title, COUNT(*) FROM team WHERE code = 'x'"), ["'c', 1"]);
    // Over no row, a column of a query in FROM is the expression behind it, computed over NULLs:
    // a value written out is itself, a column is NULL, and COALESCE takes its second argument.
    let over = |x: &str, held: &str| format!("SELECT x, COUNT(*) FROM (SELECT {x} AS x FROM team WHERE code = 'zz') AS d WHERE x = {held}");
    assert_eq!(rows(&over("7", "7")), ["7, 0"]);
    assert_eq!(rows(&over("7", "7").replace("SELECT x,", "SELECT MIN(x),")), ["NULL, 0"]);
    assert_eq!(rows(&over("title", "'c'")), ["NULL, 0"]);
    assert_eq!(rows(&over("COALESCE(code, 'q')", "'q'")), ["'q', 0"]);
    assert_eq!(rows("WITH d AS (SELECT 7 AS x FROM team WHERE code = 'zz') SELECT x, COUNT(*) FROM d WHERE x = 7"), ["7, 0"]);
    // And a column of a query around keeps its value.
    assert_eq!(
        rows("SELECT id, (SELECT t.id + COUNT(*) FROM team u WHERE t.id = 3 AND u.code = 'zz') FROM team t ORDER BY id"),
        ["1, 1", "2, 2", "3, 3"]
    );
}

/// Which of two rows that tie a slice keeps is no matter of the query's meaning. SQLite keeps the
/// one it reads first, and it reads the same join written the other way round in the other order:
/// the two queries below are one to every reading of SQL, and return two rows. So the frontend's
/// dialect reads no slice a tie can change (`sqlite::settled`), and this engine takes no
/// difference from one ([`a_choice_among_rows_is_no_difference`]).
#[test]
fn sqlite_settles_a_tie_by_the_order_it_reads_the_rows_in() {
    let ddl = "CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL); \
               CREATE TABLE staff (id INTEGER PRIMARY KEY, name TEXT, pay INTEGER)";
    let db = rusqlite::Connection::open_in_memory().expect("a database in memory");
    db.execute_batch(ddl).expect("the tables");
    db.execute_batch("INSERT INTO team VALUES (1, 'bob'), (2, 'ann'); INSERT INTO staff VALUES (1, 'ann', 5), (2, 'bob', 5)")
        .expect("the rows");
    let first = |sql: &str| -> String { db.query_row(sql, [], |row| row.get(0)).expect("one row") };
    let lite = Lite::open();
    // Two of the staff tie on their pay; with no ORDER BY every row ties.
    for slice in ["ORDER BY s.pay DESC LIMIT 1", "LIMIT 1"] {
        let a = format!("SELECT s.name FROM staff AS s JOIN team AS t ON s.name = t.title {slice}");
        let b = format!("SELECT s.name FROM team AS t JOIN staff AS s ON s.name = t.title {slice}");
        assert_ne!(first(&a), first(&b), "{slice}");
        lite.expect(&a, &b, ddl, SAME);
    }
    // A key of the rows among the sort's leaves no tie, and the two are one row.
    let slice = "ORDER BY s.pay DESC, s.id LIMIT 1";
    let a = format!("SELECT s.name FROM staff AS s JOIN team AS t ON s.name = t.title {slice}");
    let b = format!("SELECT s.name FROM team AS t JOIN staff AS s ON s.name = t.title {slice}");
    assert_eq!(first(&a), first(&b), "{slice}");
}

/// Two spellings of one statement are one program to SQLite, and one program over one database
/// returns one result whatever it leaves to the order rows are read in. The frontend's dialect
/// reads a slice a tie can change where the two queries are such spellings
/// (`sqlite::one_statement`): alike but for the case and the quotes of a name, the names the
/// tables go by, the words `AS`, `INNER`, `OUTER` and `ASC`, and `==` for `=`. `EXPLAIN` lists
/// the program: its instructions and their operands are held equal here, and those of the same
/// join written the other way round are not.
#[test]
fn sqlite_runs_two_spellings_of_a_statement_as_one_program() {
    let db = rusqlite::Connection::open_in_memory().expect("a database in memory");
    db.execute_batch(
        "CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL); \
         CREATE TABLE staff (id INTEGER PRIMARY KEY, name TEXT, team INTEGER, pay INTEGER)",
    )
    .expect("the tables");
    // The program of a statement: each instruction with its five operands, without the comment.
    // `Explain` does nothing when the program runs: its text is a line of `EXPLAIN QUERY PLAN`,
    // which names a table as the statement does.
    let program = |sql: &str| -> Vec<String> {
        let mut statement = db.prepare(&format!("EXPLAIN {sql}")).unwrap_or_else(|e| panic!("{sql}: {e}"));
        let rows = statement
            .query_map([], |row| {
                let cell = |i: usize| {
                    row.get::<_, rusqlite::types::Value>(i).map(|v| match v {
                        rusqlite::types::Value::Text(text) => text,
                        other => format!("{other:?}"),
                    })
                };
                let mut cells = (1..7).map(cell).collect::<Result<Vec<String>, _>>()?;
                if cells[0] == "Explain" {
                    cells[4].clear();
                }
                Ok(cells.join(" "))
            })
            .expect("the program");
        rows.map(|row| row.expect("an instruction")).collect()
    };
    let a = "SELECT s.name FROM staff AS s INNER JOIN team AS t ON s.name = t.title WHERE s.pay <> 3 ORDER BY s.pay DESC, s.team ASC LIMIT 1";
    for b in [
        "select S.Name from Staff as S inner join Team as T on S.name = T.title where S.pay <> 3 order by S.pay desc, S.team asc limit 1",
        "SELECT `s`.`name` FROM [staff] AS `s` INNER JOIN `team` AS [t] ON s.name = t.title WHERE s.pay <> 3 ORDER BY s.pay DESC, s.team ASC LIMIT 1",
        "SELECT s.name FROM staff s JOIN team t ON s.name == t.title WHERE s.pay != 3 ORDER BY s.pay DESC, s.team LIMIT 1",
        "SELECT x.name FROM staff AS x JOIN team AS s ON x.name = s.title WHERE x.pay <> 3 ORDER BY x.pay DESC, x.team LIMIT 1",
        "SELECT staff.name FROM staff JOIN team ON staff.name = team.title WHERE staff.pay <> 3 ORDER BY staff.pay DESC, staff.team LIMIT 1",
    ] {
        assert_eq!(program(a), program(b), "{b}");
    }
    for (a, b) in [
        (
            "SELECT s.id FROM staff AS s LEFT OUTER JOIN team AS t ON s.team = t.id LIMIT 2",
            "SELECT staff.id FROM staff LEFT JOIN team ON staff.team = team.id LIMIT 2",
        ),
        (
            "SELECT t.id, (SELECT s.name FROM staff AS s WHERE s.team = t.id LIMIT 1) FROM team AS t",
            "SELECT u.id, (SELECT v.name FROM staff v WHERE v.team = u.id LIMIT 1) FROM team u",
        ),
        (
            "SELECT d.name FROM (SELECT s.name, s.pay FROM staff AS s ORDER BY s.pay DESC LIMIT 3) AS d",
            "SELECT d.name FROM (SELECT staff.name, staff.pay FROM staff ORDER BY staff.pay DESC LIMIT 3) d",
        ),
        (
            "SELECT s.team FROM staff AS s GROUP BY s.team ORDER BY COUNT(*) DESC LIMIT 1",
            "SELECT x.team FROM staff AS x GROUP BY x.team ORDER BY COUNT(*) DESC LIMIT 1",
        ),
    ] {
        assert_eq!(program(a), program(b), "{b}");
    }
    // Another statement of the same rows is another program: the tables the other way round.
    let other = "SELECT s.name FROM team AS t INNER JOIN staff AS s ON s.name = t.title WHERE s.pay <> 3 ORDER BY s.pay DESC, s.team ASC LIMIT 1";
    assert_ne!(program(a), program(other));
}

/// The engine is the one version its verdicts are claims about, and says so.
#[test]
fn the_engine_says_which_sqlite_it_is() {
    assert_eq!(lite::version(), Ok(lite::VERSION));
    assert_eq!(lite::VERSION, "3.55.0");
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sqleq-sqlite-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    dir
}

/// A pair file headed `-- dialect: sqlite` runs on SQLite with no `--engine` (issue #509), and
/// whatever `$SQLEQ_FUZZ_ENGINE` names. Before, it ran on Postgres, and the two pairs here got
/// the opposite verdicts: a `TEXT PRIMARY KEY` holds `NULL` in SQLite and not in PostgreSQL, and
/// `LIKE` tells `A` from `a` in PostgreSQL and not in SQLite.
#[test]
fn a_pair_file_headed_sqlite_runs_on_sqlite_without_being_told() {
    let dir = scratch("header");
    let write = |name: &str, text: &str| {
        let path = dir.join(name);
        std::fs::write(&path, text).expect("write");
        path
    };
    let run = |pair: &PathBuf, env: Option<&str>, flag: Option<&str>| {
        let mut cmd = Command::new(BIN);
        cmd.arg("file").arg(pair).env_remove("SQLEQ_FUZZ_ENGINE");
        if let Some(e) = env {
            cmd.env("SQLEQ_FUZZ_ENGINE", e);
        }
        if let Some(e) = flag {
            cmd.args(["--engine", e]);
        }
        let out = cmd.output().expect("run sqleq-fuzz");
        (out.status.code(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
    };
    let engine = format!("engine: sqlite {}", lite::VERSION);
    let badge = write(
        "badge.sql",
        "-- dialect: sqlite\n\
         CREATE TABLE badge (code TEXT PRIMARY KEY, owner INTEGER);\n\
         SELECT owner FROM badge WHERE code IS NOT NULL;\n\
         SELECT owner FROM badge;\n",
    );
    let staff = write(
        "staff.sql",
        "-- dialect: sqlite\n\
         CREATE TABLE staff (id INTEGER PRIMARY KEY, name TEXT NOT NULL);\n\
         SELECT id FROM staff WHERE name LIKE 'A%';\n\
         SELECT id FROM staff WHERE name LIKE 'a%';\n",
    );
    for (env, flag) in [(None, None), (Some("postgres"), None), (Some("duckdb"), None), (None, Some("sqlite")), (Some("postgres"), Some("sqlite"))] {
        let (code, out, err) = run(&badge, env, flag);
        assert_eq!(code, Some(0), "{env:?} {flag:?}: {err}");
        assert_eq!(out.lines().next(), Some("NOT-EQUIVALENT"), "{env:?} {flag:?}: {out}");
        assert!(out.lines().any(|l| l.starts_with("counterexample: badge=[(")), "{env:?} {flag:?}: {out}");
        assert!(out.lines().any(|l| l == engine), "{env:?} {flag:?}: {out}");
        let (code, out, err) = run(&staff, env, flag);
        assert_eq!(code, Some(0), "{env:?} {flag:?}: {err}");
        assert_eq!(out.lines().next(), Some("NO-COUNTEREXAMPLE"), "{env:?} {flag:?}: {out}");
        assert!(out.lines().any(|l| l == engine), "{env:?} {flag:?}: {out}");
    }
    // An engine named against the header is refused, and names both: no verdict of Postgres's on
    // a pair written for SQLite, and none of SQLite's on one written for PostgreSQL.
    let (code, out, err) = run(&badge, None, Some("postgres"));
    assert_eq!(code, Some(2), "{out}{err}");
    assert!(out.is_empty(), "{out}");
    assert!(err.contains("`dialect: sqlite`") && err.contains("`--engine postgres`"), "{err}");
    let pg = write(
        "pg.sql",
        "-- dialect: postgres\nCREATE TABLE staff (id INTEGER PRIMARY KEY, name TEXT NOT NULL);\n\
         SELECT id FROM staff;\nSELECT id FROM staff;\n",
    );
    let (code, out, err) = run(&pg, None, Some("sqlite"));
    assert_eq!(code, Some(2), "{out}{err}");
    assert!(err.contains("`dialect: postgres`") && err.contains("`--engine sqlite` is for a pair written in sqlite"), "{err}");
    // A file with no header is what `--engine`, then the default, says it is, as before.
    let bare = write(
        "bare.sql",
        "CREATE TABLE badge (code TEXT PRIMARY KEY, owner INTEGER);\n\
         SELECT owner FROM badge WHERE code IS NOT NULL;\n\
         SELECT owner FROM badge;\n",
    );
    for (env, flag) in [(Some("sqlite"), None), (None, Some("sqlite"))] {
        let (code, out, err) = run(&bare, env, flag);
        assert_eq!(code, Some(0), "{env:?} {flag:?}: {err}");
        assert_eq!(out.lines().next(), Some("NOT-EQUIVALENT"), "{env:?} {flag:?}: {out}");
        assert!(out.lines().any(|l| l == engine), "{env:?} {flag:?}: {out}");
    }
}

/// `sqleq-fuzz --engine sqlite` runs a pair file and a batch on the engine, names it, and says
/// of a pair whose two lists it does not compare that it did not.
#[test]
fn the_command_line_names_the_engine() {
    let dir = scratch("cli");
    let run = |args: &[&str]| {
        let out = Command::new(BIN).args(args).output().expect("run sqleq-fuzz");
        assert!(out.status.success(), "{out:?}");
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let write = |name: &str, text: &str| {
        let path = dir.join(name);
        std::fs::write(&path, text).expect("write");
        path.to_string_lossy().into_owned()
    };
    let engine = format!("engine: sqlite {}", lite::VERSION);
    // Cut as SQLite cuts: a `;` in a string, a comment, a name in brackets, a backslash that
    // escapes nothing.
    let differ = write(
        "differ.sql",
        "CREATE TABLE [t] (id INTEGER PRIMARY KEY, s TEXT NOT NULL); -- one; table\n\
         SELECT id FROM t WHERE s LIKE 'a;\\';\n\
         SELECT id FROM t WHERE s = 'a;\\';\n",
    );
    let text = run(&["file", &differ, "--engine", "sqlite"]);
    assert_eq!(text.lines().next(), Some("NOT-EQUIVALENT"), "{text}");
    assert!(text.lines().any(|l| l.starts_with("counterexample: t=[(")), "{text}");
    assert!(text.lines().any(|l| l == engine), "{text}");
    let same = write(
        "same.sql",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, s TEXT NOT NULL);\n\
         SELECT id FROM t WHERE s LIKE 'A%';\n\
         SELECT id FROM t WHERE s LIKE 'a%';\n",
    );
    let text = run(&["file", &same, "--engine", "sqlite"]);
    assert_eq!(text.lines().next(), Some("NO-COUNTEREXAMPLE"), "{text}");
    assert!(text.lines().any(|l| l == engine), "{text}");
    assert!(!text.contains("engine refused: "), "{text}");

    // A query SQLite refuses: the last line says whose error it is. SQLite's message quotes the query,
    // of which the first line is kept.
    let refused = write(
        "refused.sql",
        "CREATE TABLE t (id INTEGER PRIMARY KEY);\nSELECT id FROM t;\nSELECT nope\nFROM t;\n",
    );
    let text = run(&["file", &refused, "--engine", "sqlite"]);
    assert_eq!(text.lines().next(), Some("ERROR:no such column: nope in SELECT nope"), "{text}");
    assert_eq!(text.lines().last(), Some("engine refused: no such column: nope in SELECT nope"), "{text}");

    // A final `ORDER BY` the frontend does not show the same on both sides: the engine compares
    // the rows and not the two lists, and says so, unless it is asked for the rows alone. The
    // third pair is one the frontend's SQLite dialect does not read, so its keys are not
    // compared.
    for (a, b, why) in [
        ("SELECT id FROM t ORDER BY s", "SELECT id FROM t", "order: unordered (one-side)"),
        ("SELECT id FROM t ORDER BY s", "SELECT id FROM t ORDER BY s, id", "order: unordered (differs)"),
        (
            "SELECT id FROM t WHERE typeof(s) = 'text' ORDER BY s",
            "SELECT id FROM t WHERE typeof(s) = 'text' ORDER BY s, id",
            "order: unordered (not-compared)",
        ),
    ] {
        let sorted =
            write("sorted.sql", &format!("CREATE TABLE t (id INTEGER PRIMARY KEY, s TEXT NOT NULL);\n{a};\n{b};\n"));
        let text = run(&["file", &sorted, "--engine", "sqlite"]);
        assert_eq!(text.lines().next(), Some("NO-COUNTEREXAMPLE-UNORDERED"), "{text}");
        assert!(text.lines().any(|l| l == why), "{text}");
        let text = run(&["file", &sorted, "--engine", "sqlite", "--order", "ignore"]);
        assert_eq!(text.lines().next(), Some("NO-COUNTEREXAMPLE"), "{text}");
    }
    // An `ORDER BY` that is not the query's last word orders no list.
    let inner = write(
        "inner.sql",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, s TEXT NOT NULL);\n\
         SELECT id FROM (SELECT id FROM t ORDER BY s) x;\nSELECT id FROM t;\n",
    );
    assert_eq!(run(&["file", &inner, "--engine", "sqlite"]).lines().next(), Some("NO-COUNTEREXAMPLE"));

    // A batch, on two workers.
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER NOT NULL)";
    let corpus = write(
        "corpus.csv",
        &format!(
            "\"SELECT id FROM t WHERE a / 2 = 0\",\"SELECT id FROM t WHERE a IN (-1, 0, 1)\",\"{ddl}\"\n\
             \"SELECT id FROM t WHERE a / 2 = 0\",\"SELECT id FROM t WHERE a = 0\",\"{ddl}\"\n\
             \"SELECT id FROM t\",\"DELETE FROM t\",\"{ddl}\"\n\
             \"SELECT id FROM t ORDER BY a\",\"SELECT id FROM t ORDER BY a DESC\",\"{ddl}\"\n"
        ),
    );
    let names = write("names.txt", "row0\nrow1\nrow2\nrow3\n");
    let out_json = dir.join("out.json");
    run(&["csv", &corpus, &names, &out_json.to_string_lossy(), "--engine", "sqlite", "--jobs", "2", "--trials", "40"]);
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&out_json).expect("read")).expect("json");
    let verdict = |row: &str| v[row]["verdict"].as_str().unwrap_or_default().to_string();
    assert_eq!(verdict("row0"), "NO-COUNTEREXAMPLE", "{v}");
    assert_eq!(verdict("row1"), "NOT-EQUIVALENT", "{v}");
    assert!(verdict("row2").starts_with("NOT-COMPARABLE"), "{v}");
    assert_eq!(verdict("row3"), "NO-COUNTEREXAMPLE-UNORDERED", "{v}");
    assert_eq!(v["row0"]["engine"].as_str(), Some(format!("sqlite {}", lite::VERSION).as_str()), "{v}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- Further rounds, past the fixed schedule (issue #604)

/// A table with a one-column key, which its small domain holds to three rows.
const STAFF: &str = "CREATE TABLE staff (id INTEGER PRIMARY KEY, boss INTEGER, pay INTEGER NOT NULL)";
const AT_LEAST_4: &str = "SELECT boss FROM staff GROUP BY boss HAVING count(*) >= 4";
const AT_LEAST_5: &str = "SELECT boss FROM staff GROUP BY boss HAVING count(*) >= 5";

/// The fixed schedule's ordinary trials draw a key from three values, so `staff` holds at most
/// three rows there, and the few more its literal trials give it make no group of exactly four:
/// the pair has no counterexample there. A further round gives a repeated key a value of its
/// own, so the table holds the rows it draws, and a group of exactly four tells the two apart.
/// The round is fixed by its number, and leaves the fixed schedule after it as it was.
#[test]
fn a_further_round_fills_a_table_its_key_held_to_three_rows() {
    let lite = Lite::open();
    lite.expect(AT_LEAST_4, AT_LEAST_5, STAFF, "NO-COUNTEREXAMPLE");
    let round = test_pair_sqlite(&lite.0, AT_LEAST_4, AT_LEAST_5, STAFF, CFG.round(1, None)).verdict;
    let found = match &round {
        Verdict::NotEquivalent(w) => w.clone(),
        v => panic!("{}", v.label()),
    };
    assert!(found.matches('(').count() >= 4 && found.contains("(3,"), "{found}");
    match test_pair_sqlite(&lite.0, AT_LEAST_4, AT_LEAST_5, STAFF, CFG.round(1, None)).verdict {
        Verdict::NotEquivalent(again) => assert_eq!(again, found),
        v => panic!("{}", v.label()),
    }
    lite.expect(AT_LEAST_4, AT_LEAST_5, STAFF, "NO-COUNTEREXAMPLE");
    // A key over two columns holds more than the nine rows two small domains give it.
    let visits = "CREATE TABLE visits (guest INTEGER NOT NULL, day DATE NOT NULL, spent INTEGER, PRIMARY KEY (guest, day))";
    let (a, b) = (
        "SELECT guest FROM visits GROUP BY guest HAVING count(*) > 9",
        "SELECT guest FROM visits GROUP BY guest HAVING count(*) > 10",
    );
    lite.expect(a, b, visits, "NO-COUNTEREXAMPLE");
    let found = test_pair_sqlite(&lite.0, a, b, visits, CFG.round(2, None)).verdict;
    assert!(matches!(found, Verdict::NotEquivalent(_)), "{}", found.label());
    // A round past its time begins no trial.
    let over = CFG.round(1, Some(std::time::Instant::now()));
    let o = test_pair_sqlite(&lite.0, AT_LEAST_4, AT_LEAST_5, STAFF, over);
    assert!(o.timing.trial_ms.is_empty(), "{} trials ran", o.timing.trial_ms.len());
    assert!(!matches!(o.verdict, Verdict::NotEquivalent(_)), "{}", o.verdict.label());
}

/// A statement of a round is given a second, where a statement of the fixed schedule is given
/// ten: a join of six tables of forty rows is not waited for, and ends the round with no
/// verdict on the pair.
#[test]
fn a_rounds_statement_is_given_a_second() {
    let lite = Lite::open();
    let (a, b) = (
        "SELECT count(*) FROM staff a, staff b, staff c, staff d, staff e, staff f",
        "SELECT count(f.id) FROM staff a, staff b, staff c, staff d, staff e, staff f",
    );
    let began = std::time::Instant::now();
    let o = test_pair_sqlite(&lite.0, a, b, STAFF, CFG.round(2, None));
    let took = began.elapsed();
    assert!(!o.verdict.found_none() && !matches!(o.verdict, Verdict::NotEquivalent(_)), "{}", o.verdict.label());
    assert!(took < std::time::Duration::from_secs(8), "{took:?}");
    // The same pair on the fixed schedule, whose tables the key holds to three rows, runs through.
    lite.expect(a, b, STAFF, "NO-COUNTEREXAMPLE");
}

/// `sqleq-fuzz --budget` goes on past the fixed schedule and names the round that found the
/// counterexample; `--further` with that number finds it again, and one round fewer does not.
/// Neither option, and the pair is answered as it always was.
#[test]
fn further_n_repeats_what_a_budget_found() {
    let dir = scratch("further");
    let pair = dir.join("visits.sql");
    std::fs::write(
        &pair,
        "-- dialect: sqlite\n\
         CREATE TABLE visits (guest INTEGER NOT NULL, day DATE NOT NULL, spent INTEGER, PRIMARY KEY (guest, day));\n\
         SELECT guest FROM visits GROUP BY guest HAVING count(*) > 9;\n\
         SELECT guest FROM visits GROUP BY guest HAVING count(*) > 10;\n",
    )
    .expect("write");
    let run = |more: &[&str]| {
        let out = Command::new(BIN).arg("file").arg(&pair).args(more).output().expect("run sqleq-fuzz");
        (out.status.code(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
    };
    let (code, fixed, _) = run(&[]);
    assert_eq!(code, Some(0));
    assert!(fixed.starts_with("NO-COUNTEREXAMPLE\n") && !fixed.contains("further:"), "{fixed}");
    let (_, budgeted, _) = run(&["--budget", "30"]);
    assert!(budgeted.starts_with("NOT-EQUIVALENT\ncounterexample: visits=["), "{budgeted}");
    let round = budgeted.lines().find_map(|l| l.strip_prefix("further: round ")).expect("the round is named");
    let n: usize = round.split(' ').next().and_then(|n| n.parse().ok()).expect("a number");
    assert_eq!(round, format!("{n} (40 rows, 16 trials)"), "{budgeted}");
    assert_eq!(n, 2);
    // The same report from the rounds alone, and with more of them allowed.
    assert_eq!(run(&["--further", &n.to_string()]).1, budgeted);
    assert_eq!(run(&["--further", "9"]).1, budgeted);
    assert_eq!(run(&["--further", "9", "--budget", "30"]).1, budgeted);
    // One round fewer is the fixed schedule's answer, and so are no rounds and no time.
    assert_eq!(run(&["--further", &(n - 1).to_string()]).1, fixed);
    assert_eq!(run(&["--further", "0"]).1, fixed);
    assert_eq!(run(&["--budget", "0"]).1, fixed);
    // Neither option takes anything but a number.
    for bad in [&["--budget", "soon"][..], &["--budget", "-1"], &["--further", "-1"], &["--further", "2.5"], &["--budget"]] {
        let (code, out, err) = run(bad);
        assert_eq!(code, Some(2), "{bad:?}: {out}{err}");
        assert!(out.is_empty() && err.contains("takes a number of"), "{bad:?}: {out}{err}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
