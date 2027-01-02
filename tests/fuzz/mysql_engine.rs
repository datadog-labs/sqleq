// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! `sqleq-fuzz --engine mysql`: a pair as MySQL 8.4 runs it.
//!
//! The first test is the reason the engine exists: pairs that Postgres and MySQL answer
//! differently, each run on both, so that a verdict of this engine is shown to be MySQL's. The
//! rest hold the engine to what its module says of it: strings compared by identity, MySQL's own
//! equality deciding what differs, a float compared as a number, rows the DDL allows, the clock
//! as an input, no value MySQL chose taken for a difference, nothing run that was not read as a
//! `SELECT` over the pair's own tables, nothing left on the server, and a batch that outlives
//! its connection.
//!
//! The tests run on the MySQL 8.4 server `$SQLEQ_MYSQL_URL` names. Without one they are skipped,
//! unless `$SQLEQ_MYSQL_REQUIRED` is set, as CI sets it. The Postgres half of the first test
//! starts a private cluster and is skipped without a PostgreSQL 17, unless `$SQLEQ_PG_REQUIRED`
//! is set.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use mysql::prelude::Queryable;
use sqleq::fuzz::my::{self, test_pair_mysql, test_pair_mysql_sorted};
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

fn required() -> bool {
    std::env::var_os("SQLEQ_MYSQL_REQUIRED").is_some()
}

/// A session on the server, or `None` when there is none to ask.
struct My(my::Session);

impl My {
    fn open() -> Option<My> {
        match my::Server::connect().and_then(|server| server.session()) {
            Ok(session) => Some(My(session)),
            Err(e) if !required() => {
                eprintln!("skipped, no MySQL {}: {e}", my::SERIES);
                None
            }
            Err(e) => panic!("{e}"),
        }
    }

    fn outcome(&mut self, a: &str, b: &str, ddl: &str) -> Outcome {
        test_pair_mysql(&mut self.0, a, b, ddl, CFG)
    }

    fn label(&mut self, a: &str, b: &str, ddl: &str) -> String {
        self.outcome(a, b, ddl).verdict.label()
    }

    /// The part of the pair's label before its `:`.
    fn kind(&mut self, a: &str, b: &str, ddl: &str) -> String {
        kind(&self.label(a, b, ddl))
    }

    #[track_caller]
    fn expect(&mut self, a: &str, b: &str, ddl: &str, want: &str) {
        let got = self.label(a, b, ddl);
        assert_eq!(kind(&got), want, "{got}\n  A: {a}\n  B: {b}\n  DDL: {ddl}");
    }

    /// The pair as `sqleq-fuzz` runs it: the two lists read by the columns the frontend finds
    /// each query to sort by. With the finding.
    fn sorted_as_found(&mut self, a: &str, b: &str, ddl: &str) -> (Verdict, Option<sqleq::Orderings>) {
        let found = sqleq::pair_orderings(&format!("{ddl};\n{a};\n{b};"), sqleq::Dialect::MySql);
        let unsorted = [None, None];
        let sort = found.as_ref().map_or(&unsorted, |found| &found.sorted);
        (test_pair_mysql_sorted(&mut self.0, a, b, ddl, CFG, sort).verdict, found)
    }

    /// The pair's label with the two lists read by the columns given, `a`'s then `b`'s, from 0.
    #[track_caller]
    fn expect_sorted(&mut self, a: &str, b: &str, ddl: &str, columns: [Option<&[usize]>; 2], width: usize, want: &str) {
        let keys = |c: Option<&[usize]>| c.map(|c| sqleq::SortKeys { columns: c.to_vec(), width });
        let got = test_pair_mysql_sorted(&mut self.0, a, b, ddl, CFG, &[keys(columns[0]), keys(columns[1])]).verdict.label();
        assert_eq!(kind(&got), want, "{got}\n  A: {a}\n  B: {b}\n  DDL: {ddl}");
    }
}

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

/// A connection of the test's own, to look at the server from outside the engine.
fn outside() -> mysql::Conn {
    let url = std::env::var(my::URL_VAR).expect("the server's URL");
    mysql::Conn::new(mysql::Opts::from_url(&url).expect("a MySQL URL")).expect("connect")
}

const NUMBERS: &str = "CREATE TABLE t (id INT PRIMARY KEY, a INT NOT NULL)";
const NULLABLE: &str = "CREATE TABLE t (id INT PRIMARY KEY, a INT)";
const STRINGS: &str = "CREATE TABLE t (id INT PRIMARY KEY, s VARCHAR(5) NOT NULL)";

/// Each pair is equivalent to one of the two databases and not to the other. `(a, b, ddl, MySQL's
/// answer, Postgres's)`.
#[test]
fn a_pair_is_read_as_mysql_reads_it() {
    let Some(mut my) = My::open() else { return };
    let mut pg = postgres();
    let same = "NO-COUNTEREXAMPLE";
    let differ = "NOT-EQUIVALENT";
    for (a, b, ddl, on_mysql, on_postgres) in [
        // `/` between integers: a decimal to MySQL (1 / 2 is 0.5000), an integer to Postgres.
        (
            "SELECT id FROM t WHERE a / 2 = 0 AND a >= 0",
            "SELECT id FROM t WHERE a = 0 OR a = 1",
            NUMBERS,
            differ,
            same,
        ),
        ("SELECT id, a / 2 * 2 FROM t", "SELECT id, a FROM t", NUMBERS, same, differ),
        // `||`: OR to MySQL, of two strings read as numbers; concatenation to Postgres.
        (
            "SELECT id FROM t WHERE (s || 'x') = 'ax'",
            "SELECT id FROM t WHERE s = 'a'",
            STRINGS,
            differ,
            same,
        ),
        // A NULL sorts first to MySQL and last to Postgres.
        (
            "SELECT id FROM t ORDER BY a, id LIMIT 1",
            "SELECT id FROM t ORDER BY a IS NULL, a, id LIMIT 1",
            NULLABLE,
            differ,
            same,
        ),
        (
            "SELECT id FROM t ORDER BY a, id LIMIT 1",
            "SELECT id FROM t ORDER BY a IS NOT NULL, a, id LIMIT 1",
            NULLABLE,
            same,
            differ,
        ),
    ] {
        my.expect(a, b, ddl, on_mysql);
        if let Some((_, client)) = &mut pg {
            let got = test_pair_pg(client, a, b, ddl, CFG).verdict.label();
            assert_eq!(kind(&got), on_postgres, "on Postgres: {got}\n  A: {a}\n  B: {b}");
        }
    }
    // A string against a number: compared as numbers by MySQL, so '1', '01' and '1.0' all equal
    // 1 and only one of them equals '1'. Postgres does not run it.
    my.expect("SELECT id FROM t WHERE s = 1", "SELECT id FROM t WHERE s = '1'", STRINGS, differ);
    // A condition is a number.
    my.expect("SELECT SUM(a > 1) FROM t", "SELECT SUM(IF(a > 1, 1, 0)) FROM t", NUMBERS, same);
}

/// MySQL 8.4 returns other rows the second time it runs a prepared statement than the first where
/// a `WITH` query is read in `FROM` and under `NOT IN`: here it loses the row `NOT IN` has nothing
/// to do with. Each instance is read by statements prepared for it, so the pair, equivalent on
/// every instance, has no counterexample on the second.
#[test]
fn every_instance_is_read_by_statements_prepared_for_it() {
    let Some(mut my) = My::open() else { return };
    my.expect(
        "WITH q AS (SELECT id, a, COUNT(*) AS c FROM t GROUP BY id) SELECT id, a FROM q WHERE c = 1 \
         UNION SELECT id, a FROM t WHERE id NOT IN (SELECT id FROM q WHERE c = 1)",
        "SELECT id, a FROM t",
        NUMBERS,
        "NO-COUNTEREXAMPLE",
    );
}

/// Under `utf8mb4_0900_bin`: case and a trailing space are told apart, as Postgres tells them,
/// and a string that is not compared so is not compared at all.
#[test]
fn strings_are_compared_by_identity() {
    let Some(mut my) = My::open() else { return };
    my.expect("SELECT id FROM t WHERE s = 'a'", "SELECT id FROM t WHERE s = 'A'", STRINGS, "NOT-EQUIVALENT");
    my.expect("SELECT id FROM t WHERE s = 'a'", "SELECT id FROM t WHERE s = 'a '", STRINGS, "NOT-EQUIVALENT");
    my.expect("SELECT DISTINCT s FROM t", "SELECT s FROM t GROUP BY s", STRINGS, "NO-COUNTEREXAMPLE");
    my.expect(
        "SELECT COUNT(DISTINCT s) FROM t",
        "SELECT COUNT(DISTINCT LOWER(s)) FROM t",
        STRINGS,
        "NOT-EQUIVALENT",
    );

    // A column of another collation, a table of another character set, a statement that names
    // one: none is this comparison.
    for ddl in [
        "CREATE TABLE t (id INT PRIMARY KEY, s VARCHAR(5) COLLATE utf8mb4_0900_ai_ci NOT NULL)",
        "CREATE TABLE t (id INT PRIMARY KEY, s VARCHAR(5) NOT NULL) DEFAULT CHARSET=utf8mb4",
        "CREATE TABLE t (id INT PRIMARY KEY, s VARCHAR(5) NOT NULL) DEFAULT CHARSET=latin1",
    ] {
        let got = my.label("SELECT id FROM t WHERE s = 'a'", "SELECT id FROM t WHERE s = 'A'", ddl);
        assert!(got.starts_with("NOT-COMPARABLE:collation"), "{got}\n  DDL: {ddl}");
    }
    for a in [
        "SELECT id FROM t WHERE s COLLATE utf8mb4_0900_ai_ci = 'a'",
        "SELECT id FROM t WHERE s = _latin1'a'",
        "SELECT id FROM t WHERE CONVERT(s USING latin1) = 'a'",
        "SELECT id FROM t WHERE s = N'a'",
        // A string of `utf8mb3_general_ci`, and a JSON value's, which is compared with padding.
        "SELECT id FROM t WHERE CAST(s AS NCHAR) = 'a'",
        "SELECT id FROM t WHERE s->>'$.a' = 'a'",
    ] {
        let got = my.label(a, "SELECT id FROM t WHERE s = 'a'", STRINGS);
        assert!(got.starts_with("NOT-COMPARABLE:collation"), "{got}\n  A: {a}");
    }
    // A string is given a letter of more than one byte.
    match my.outcome("SELECT id, LENGTH(s) FROM t", "SELECT id, CHAR_LENGTH(s) FROM t", STRINGS).verdict {
        Verdict::NotEquivalent(ce) => assert!(!ce.is_ascii(), "{ce}"),
        other => panic!("{}", other.label()),
    }
    // Named in the DDL, the binary collation is the one every string has anyway.
    my.expect(
        "SELECT id FROM t WHERE s = 'a'",
        "SELECT id FROM t WHERE s IN ('a')",
        "CREATE TABLE t (id INT PRIMARY KEY, s VARCHAR(5) COLLATE utf8mb4_0900_bin NOT NULL)",
        "NO-COUNTEREXAMPLE",
    );
}

/// Two results that differ as text are the same when MySQL's `EXCEPT ALL` finds no row of one
/// missing from the other, and the engine asks it.
#[test]
fn mysqls_own_equality_decides_what_differs() {
    let Some(mut my) = My::open() else { return };
    // `1` and `1.0`.
    let o = my.outcome("SELECT id, a FROM t", "SELECT id, a + 0.0 FROM t", NUMBERS);
    assert_eq!(o.verdict.label(), "NO-COUNTEREXAMPLE");
    assert!(o.timing.eq_agreed > 0, "MySQL was never asked: {:?}", o.timing);
    my.expect("SELECT id, a FROM t", "SELECT id, a + 0.5 FROM t", NUMBERS, "NOT-EQUIVALENT");
    // Rows of two widths are no one's same rows.
    my.expect("SELECT id FROM t", "SELECT id, a FROM t", NUMBERS, "NOT-EQUIVALENT");
    // A NULL is not the value a column of bits holds for zero, though both are sent as nothing
    // a terminal would show.
    my.expect(
        "SELECT id, b FROM t",
        "SELECT id, IFNULL(b, b'0') FROM t",
        "CREATE TABLE t (id INT PRIMARY KEY, b BIT(1))",
        "NOT-EQUIVALENT",
    );
}

/// A `FLOAT` or a `DOUBLE` is a number, whatever digits it is sent as: `-0` is `0`, and the last
/// digits of a sum or a variance, which are the order's the rows were read in, are no difference.
#[test]
fn a_float_is_compared_as_a_number() {
    let Some(mut my) = My::open() else { return };
    let same = "NO-COUNTEREXAMPLE";
    let floats = "CREATE TABLE t (id INT PRIMARY KEY, f DOUBLE NOT NULL)";
    my.expect("SELECT id, -f FROM t", "SELECT id, 0 - f FROM t", floats, same);
    let two = "CREATE TABLE t (a INT NOT NULL, f DOUBLE NOT NULL); CREATE TABLE u (a INT NOT NULL, f DOUBLE NOT NULL)";
    for select in ["VAR_POP(a)", "STDDEV_SAMP(a), AVG(f)", "SUM(f / 3)", "a, SUM(f / 3), COUNT(*)"] {
        let group = if select.starts_with("a,") { " GROUP BY a" } else { "" };
        let a = format!("SELECT {select} FROM (SELECT a, f FROM t UNION ALL SELECT a, f FROM u) x{group}");
        let b = format!("SELECT {select} FROM (SELECT a, f FROM u UNION ALL SELECT a, f FROM t) x{group}");
        my.expect(&a, &b, two, same);
    }
    // Another number is a difference, and so is a number where the other side has none.
    my.expect("SELECT id, f FROM t", "SELECT id, f + 0.001 FROM t", floats, "NOT-EQUIVALENT");
    my.expect("SELECT id, f FROM t", "SELECT id, NULLIF(f, 1) FROM t", floats, "NOT-EQUIVALENT");
    // Beside a float, what is no float is still MySQL's to compare: `1` and `1.0`.
    my.expect("SELECT id, f FROM t", "SELECT id + 0.0, f FROM t", floats, same);
    my.expect("SELECT id, f FROM t", "SELECT id + 1, f FROM t", floats, "NOT-EQUIVALENT");
}

/// Two queries that return the same rows as two lists are told apart, with the instance (#474):
/// two orderings, and an ordering on one side only. Rows that tie on every key are no
/// difference, nor is an ordering spelled another way.
#[test]
fn the_same_rows_in_another_order_are_a_counterexample_of_their_own() {
    let Some(mut my) = My::open() else { return };
    let ddl = "CREATE TABLE t (id INT PRIMARY KEY, a INT NOT NULL, b INT, s VARCHAR(5) NOT NULL)";
    for (a, b, order) in [
        ("SELECT a, b FROM t ORDER BY a", "SELECT a, b FROM t ORDER BY a DESC", sqleq::Unordered::Differs),
        ("SELECT a, b FROM t ORDER BY a, b", "SELECT a, b FROM t ORDER BY b, a", sqleq::Unordered::Differs),
        ("SELECT s, a FROM t ORDER BY s", "SELECT s, a FROM t ORDER BY s DESC", sqleq::Unordered::Differs),
        ("SELECT id, a FROM t ORDER BY a", "SELECT id, a FROM t", sqleq::Unordered::OneSide),
        ("SELECT id, a FROM t", "SELECT id, a FROM t ORDER BY 2 DESC", sqleq::Unordered::OneSide),
    ] {
        let (v, found) = my.sorted_as_found(a, b, ddl);
        assert_eq!(found.as_ref().map(|f| f.order), Some(sqleq::Order::Unordered(order)), "\n  A: {a}\n  B: {b}");
        let Verdict::NotEquivalentOrder(witness) = &v else { panic!("{}\n  A: {a}\n  B: {b}", v.label()) };
        assert!(witness.starts_with("order: the same rows, and ") && witness.contains("  |  t=["), "{witness}");
        assert_eq!(v.label(), "NOT-EQUIVALENT-ORDER");
        // Without the columns the engine compares the rows alone, as before.
        my.expect(a, b, ddl, "NO-COUNTEREXAMPLE");
    }
    // One ordering spelled two ways is one.
    let (a, b) = ("SELECT a, b FROM t ORDER BY a", "SELECT a, b FROM t ORDER BY 1 ASC");
    let (v, found) = my.sorted_as_found(a, b, ddl);
    assert_eq!(found.as_ref().map(|f| f.order), Some(sqleq::Order::Same));
    assert!(found.is_some_and(|f| f.sorted.iter().all(Option::is_some)), "the two lists are read");
    assert_eq!(v.label(), "NO-COUNTEREXAMPLE");
    // The rows that tie on `a` come in the order of `id` in one list alone, and both lists are
    // sorted by `a`: the frontend does not show the two orders the same, and no list read by the
    // columns it returns breaks the other's.
    let (a, b) = ("SELECT a, b FROM t ORDER BY a", "SELECT a, b FROM t ORDER BY a, id DESC");
    let (v, found) = my.sorted_as_found(a, b, ddl);
    assert_eq!(v.label_ordered(found.map(|f| f.order)), "NO-COUNTEREXAMPLE-UNORDERED");
}

/// Where nothing is said of the order, and how a key is read: a difference in the rows is the
/// stronger finding; a trial that compares the number of rows alone reads no order; a float is a
/// number, to the tolerance two bags of them are compared to; a type MySQL sends more than one
/// text for a value of is not read; nor are two results MySQL calls the same rows where their
/// texts differ.
#[test]
fn the_order_is_read_only_of_the_same_texts_as_two_lists() {
    let Some(mut my) = My::open() else { return };
    let ddl = "CREATE TABLE t (id INT PRIMARY KEY, a INT NOT NULL, f DOUBLE NOT NULL, j JSON NOT NULL)";
    let one = Some(&[0usize][..]);
    for (a, b, columns, width, want) in [
        ("SELECT a FROM t ORDER BY a", "SELECT a FROM t WHERE a > 0 ORDER BY a DESC", [one, one], 1, "NOT-EQUIVALENT"),
        ("SELECT id FROM t ORDER BY a LIMIT 2", "SELECT id FROM t ORDER BY a DESC LIMIT 2", [one, one], 1, "NO-COUNTEREXAMPLE"),
        // A float is read as a number: two orders of two numbers are two lists.
        ("SELECT f FROM t ORDER BY f", "SELECT f FROM t ORDER BY f DESC", [one, one], 1, "NOT-EQUIVALENT-ORDER"),
        // `-0` and `0` are one number, wherever each list has which.
        ("SELECT f * 0 FROM t ORDER BY 1", "SELECT f * 0 FROM t ORDER BY 1, id DESC", [one, one], 1, "NO-COUNTEREXAMPLE"),
        // What sorts after a float is not read: its last digits are no part of the value here.
        ("SELECT f, id FROM t ORDER BY f, id", "SELECT f, id FROM t ORDER BY f, id DESC", [Some(&[0, 1][..]), Some(&[0, 1][..])], 2, "NO-COUNTEREXAMPLE"),
        // A JSON value is not read by its text.
        ("SELECT j FROM t ORDER BY id", "SELECT j FROM t ORDER BY id DESC", [one, one], 1, "NO-COUNTEREXAMPLE"),
        // `1` and `1.0` are the same rows to MySQL and two texts: the order is not read there.
        ("SELECT a FROM t ORDER BY a", "SELECT a + 0.0 FROM t ORDER BY a DESC", [one, one], 1, "NO-COUNTEREXAMPLE"),
        // Columns read against a result of three columns say nothing of one of one.
        ("SELECT a FROM t ORDER BY a", "SELECT a FROM t ORDER BY a DESC", [one, one], 3, "NO-COUNTEREXAMPLE"),
    ] {
        my.expect_sorted(a, b, ddl, columns, width, want);
    }
}

const FAMILY: &str = "\
CREATE TABLE parent (
  id INT PRIMARY KEY,
  e ENUM('x', 'y') NOT NULL,
  c INT,
  u INT UNSIGNED UNIQUE,
  g INT AS (c + 1) STORED,
  CONSTRAINT positive CHECK (c > 0)
);
CREATE TABLE child (
  id INT PRIMARY KEY AUTO_INCREMENT,
  p INT NOT NULL,
  CONSTRAINT child_parent FOREIGN KEY (p) REFERENCES parent (id)
);
CREATE INDEX child_p ON child (p);
ALTER TABLE child ADD COLUMN note VARCHAR(3)";

/// MySQL is given every row and keeps the ones the DDL allows: a pair that differs only on a
/// row a constraint forbids does not differ.
#[test]
fn the_rows_are_ones_the_ddl_allows() {
    let Some(mut my) = My::open() else { return };
    let same = "NO-COUNTEREXAMPLE";
    for (a, b) in [
        // The foreign key: every child has its parent.
        ("SELECT c.id FROM child c JOIN parent p ON c.p = p.id", "SELECT id FROM child"),
        // The check, the labels of the enum, the unsigned column.
        ("SELECT id FROM parent WHERE c > 0 OR c IS NULL", "SELECT id FROM parent"),
        ("SELECT id FROM parent WHERE e IN ('x', 'y')", "SELECT id FROM parent"),
        ("SELECT id FROM parent WHERE u >= 0 OR u IS NULL", "SELECT id FROM parent"),
        // The unique index, which a NULL is no duplicate under.
        (
            "SELECT u FROM parent WHERE u IS NOT NULL",
            "SELECT DISTINCT u FROM parent WHERE u IS NOT NULL",
        ),
        // The generated column is MySQL's to compute.
        ("SELECT id, g FROM parent", "SELECT id, c + 1 FROM parent"),
        // The column an ALTER added is there, and holds no more than its width.
        (
            "SELECT id, note FROM child",
            "SELECT id, note FROM child WHERE note IS NULL OR CHAR_LENGTH(note) <= 3",
        ),
    ] {
        let o = my.outcome(a, b, FAMILY);
        assert_eq!(o.verdict.label(), same, "\n  A: {a}\n  B: {b}");
        assert_eq!(o.timing.caveat(), None, "\n  A: {a}\n  B: {b}");
    }
    // And the tables do hold rows, the child's among them.
    for (a, b) in [
        ("SELECT id FROM child", "SELECT id FROM child WHERE 1 = 0"),
        ("SELECT id FROM parent WHERE e = 'x'", "SELECT id FROM parent"),
        ("SELECT id FROM parent WHERE c IS NOT NULL", "SELECT id FROM parent"),
        ("SELECT p.id FROM parent p JOIN child c ON c.p = p.id", "SELECT p FROM child WHERE p = 0"),
    ] {
        my.expect(a, b, FAMILY, "NOT-EQUIVALENT");
    }
    // A value beyond the small domain is tried where the type has one: a negative number, which
    // an unsigned column does not hold.
    my.expect("SELECT id FROM t WHERE a >= 0", "SELECT id FROM t", NUMBERS, "NOT-EQUIVALENT");
    my.expect(
        "SELECT id FROM t WHERE a >= 0",
        "SELECT id FROM t",
        "CREATE TABLE t (id INT PRIMARY KEY, a INT UNSIGNED NOT NULL)",
        same,
    );
    // A default is no constraint: a column that has one holds other values too, where a column
    // MySQL computes holds only what it computes.
    let defaults = "CREATE TABLE t (id INT PRIMARY KEY, x INT DEFAULT (1 + 1), \
                    ts TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP, \
                    y INT AS (id + 1) VIRTUAL)";
    my.expect("SELECT id FROM t WHERE x = 2", "SELECT id FROM t", defaults, "NOT-EQUIVALENT");
    my.expect("SELECT id FROM t WHERE ts = NOW()", "SELECT id FROM t", defaults, "NOT-EQUIVALENT");
    my.expect("SELECT id FROM t WHERE y = id + 1", "SELECT id FROM t", defaults, same);
    // A table that would keep a trial's rows is not loaded.
    let got = my.label(
        "SELECT id FROM t",
        "SELECT id FROM t WHERE a IS NOT NULL",
        "CREATE TABLE t (id INT PRIMARY KEY, a INT) ENGINE=MyISAM",
    );
    assert!(got.starts_with("NOT-COMPARABLE:ddl: table t is MyISAM"), "{got}");
    // The DDL runs as written: a child before its parent is MySQL's error.
    let got = my.label(
        "SELECT id FROM child",
        "SELECT id FROM child WHERE p IS NOT NULL",
        "CREATE TABLE child (id INT PRIMARY KEY, p INT, FOREIGN KEY (p) REFERENCES parent (id));
         CREATE TABLE parent (id INT PRIMARY KEY)",
    );
    assert!(got.starts_with("ERROR:ddl: "), "{got}");
}

/// Sittings of a course, each in a venue, and who is enrolled in one: a `CHECK` list and a `CHECK`
/// range on columns of a key, and two foreign keys of several columns. No row drawn column by
/// column from the small domains is one `sitting` takes, and so none is one `enrol` takes.
const TERMS: &str = "\
CREATE TABLE venue (hall varchar(12), room varchar(6), seats numeric(4,0), PRIMARY KEY (hall, room));
CREATE TABLE sitting (
  course varchar(8), part varchar(8),
  term varchar(6) CHECK (term IN ('Fall', 'Winter', 'Spring', 'Summer')),
  yr numeric(4,0) CHECK (yr > 1701 AND yr < 2100),
  hall varchar(12), room varchar(6),
  PRIMARY KEY (course, part, term, yr),
  FOREIGN KEY (hall, room) REFERENCES venue (hall, room)
);
CREATE TABLE enrol (
  who varchar(5), course varchar(8), part varchar(8), term varchar(6), yr numeric(4,0), mark varchar(2),
  PRIMARY KEY (who, course, part, term, yr),
  FOREIGN KEY (course, part, term, yr) REFERENCES sitting (course, part, term, yr)
)";

/// A table whose every row a `CHECK` holds to values outside the small domains.
const GADGET: &str = "CREATE TABLE gadget (id int PRIMARY KEY, \
    state varchar(8) NOT NULL CHECK (state IN ('on', 'off')), level int NOT NULL CHECK (level >= 10))";

/// Issue #603. Such a table was empty on every trial, and the pair was compared over no rows of
/// it. The constraint trials draw a column by what its `CHECK` accepts and fill a foreign key
/// from a row of the table it references, so the table holds rows; MySQL still decides which.
#[test]
fn a_table_its_constraints_kept_empty_holds_rows() {
    let Some(mut my) = My::open() else { return };
    let o = my.outcome("SELECT who FROM enrol", "SELECT who FROM enrol WHERE mark IS NOT NULL", TERMS);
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
        // The column's values are the ones its `CHECK` accepts, at the bound and past it.
        ("SELECT id FROM gadget", "SELECT id FROM gadget WHERE level > 10", GADGET, ",10)"),
        ("SELECT id FROM gadget", "SELECT id FROM gadget WHERE level < 10", GADGET, "gadget=[("),
        ("SELECT id FROM gadget", "SELECT id FROM gadget WHERE state = 'on'", GADGET, "'off'"),
        // Both ends of a range, and a value the pair itself names inside it.
        ("SELECT course FROM sitting", "SELECT course FROM sitting WHERE yr > 1702", TERMS, ",1702,"),
        ("SELECT course FROM sitting", "SELECT course FROM sitting WHERE yr < 2099", TERMS, ",2099,"),
        ("SELECT course FROM sitting", "SELECT course FROM sitting WHERE yr <> 2009", TERMS, ",2009,"),
        // A key that may be NULL is NULL in some rows and names a row in others.
        ("SELECT course FROM sitting", "SELECT course FROM sitting WHERE hall IS NULL", TERMS, "sitting=[("),
        ("SELECT course FROM sitting", "SELECT course FROM sitting WHERE hall IS NOT NULL", TERMS, "NULL"),
    ] {
        match my.outcome(a, b, ddl).verdict {
            Verdict::NotEquivalent(w) => assert!(w.contains(holds), "{w}\n  A: {a}\n  B: {b}"),
            v => panic!("{}\n  A: {a}\n  B: {b}", v.label()),
        }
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
        let o = my.outcome(a, b, ddl);
        assert_eq!(o.verdict.label(), "NO-COUNTEREXAMPLE", "\n  A: {a}\n  B: {b}");
        assert_eq!(o.timing.caveat(), None, "\n  A: {a}\n  B: {b}");
        assert_eq!(o.timing.constraint_trials, CFG.trials / 4, "\n  A: {a}\n  B: {b}");
    }
    // A schema with no `CHECK` to draw by and no foreign key is given none of these trials, so
    // its pair runs the trials it ran. A `REFERENCES` on a column is no foreign key to MySQL.
    for ddl in [
        NUMBERS,
        "CREATE TABLE t (id INT PRIMARY KEY, a INT, b INT, CHECK (a <= b))",
        "CREATE TABLE p (id INT PRIMARY KEY); CREATE TABLE t (id INT PRIMARY KEY, a INT REFERENCES p (id))",
    ] {
        let o = my.outcome("SELECT id FROM t", "SELECT id FROM t WHERE 1 = 1", ddl);
        assert_eq!(o.verdict.label(), "NO-COUNTEREXAMPLE", "{ddl}");
        assert_eq!(o.timing.constraint_trials, 0, "{ddl}");
    }
    // A foreign key alone is reason for them, and a `CHECK` that holds a column alone.
    for ddl in [
        "CREATE TABLE p (id INT PRIMARY KEY); \
         CREATE TABLE t (id INT PRIMARY KEY, a INT, FOREIGN KEY (a) REFERENCES p (id))",
        "CREATE TABLE t (id INT PRIMARY KEY, a INT CHECK (a < 0))",
        "CREATE TABLE t (id INT PRIMARY KEY, a INT); ALTER TABLE t ADD CONSTRAINT low CHECK (a < 0)",
    ] {
        let o = my.outcome("SELECT id FROM t", "SELECT id FROM t WHERE 1 = 1", ddl);
        assert_eq!(o.verdict.label(), "NO-COUNTEREXAMPLE", "{ddl}");
        assert_eq!(o.timing.constraint_trials, CFG.trials / 4, "{ddl}");
    }
}

const DATES: &str = "CREATE TABLE t (id INT PRIMARY KEY, d DATE NOT NULL, ts DATETIME NOT NULL)";

#[test]
fn the_clock_is_an_input() {
    let Some(mut my) = My::open() else { return };
    // Equivalent at one instant, the middle one of the generated dates, and not at the others.
    match my.outcome("SELECT id FROM t WHERE d < CURDATE()", "SELECT id FROM t WHERE d < '2020-01-02'", DATES).verdict {
        Verdict::NotEquivalent(ce) => assert!(ce.starts_with("clock: "), "{ce}"),
        other => panic!("{}", other.label()),
    }
    // Every reading of the statement's start is one instant.
    for (a, b) in [
        ("SELECT id FROM t WHERE ts < NOW()", "SELECT id FROM t WHERE ts < CURRENT_TIMESTAMP"),
        ("SELECT id FROM t WHERE ts < NOW()", "SELECT id FROM t WHERE ts < LOCALTIMESTAMP()"),
        ("SELECT id FROM t WHERE d < CURDATE()", "SELECT id FROM t WHERE d < DATE(NOW())"),
        ("SELECT id, UNIX_TIMESTAMP() FROM t", "SELECT id, UNIX_TIMESTAMP(NOW()) FROM t"),
        ("SELECT id, UTC_TIMESTAMP() FROM t", "SELECT id, NOW() FROM t"),
    ] {
        my.expect(a, b, DATES, "NO-COUNTEREXAMPLE");
    }
    // A pair that does not read the clock is not told it.
    match my.outcome("SELECT id FROM t WHERE d < '2020-01-02'", "SELECT id FROM t", DATES).verdict {
        Verdict::NotEquivalent(ce) => assert!(ce.starts_with("t=["), "{ce}"),
        other => panic!("{}", other.label()),
    }
    // What no setting holds still is not compared.
    for a in [
        "SELECT id FROM t WHERE ts < SYSDATE()",
        "SELECT id, RAND() FROM t",
        "SELECT id, UUID() FROM t",
        "SELECT id FROM t ORDER BY RAND() LIMIT 1",
        // A call is one whatever quotes its name is in.
        "SELECT id, `rand`() FROM t",
        "SELECT id FROM t WHERE `sleep`(0) = 0",
        "SELECT id, `release_all_locks`() FROM t",
    ] {
        my.expect(a, "SELECT id FROM t", DATES, "NONDET-SKIP");
    }
}

/// Nothing of a pair is sent that was not read as a `SELECT` over its own tables, created by
/// DDL that creates only those.
#[test]
fn only_a_select_over_the_pairs_own_tables_is_run() {
    let Some(mut my) = My::open() else { return };
    let plain = "SELECT id FROM t";
    for a in [
        "DELETE FROM t",
        "UPDATE t SET a = 1",
        "INSERT INTO t VALUES (9, 9)",
        "SELECT id FROM t; DROP TABLE t",
        "SELECT user FROM mysql.user",
        "SELECT id FROM t WHERE a = ?",
        "SELECT id FROM t WHERE a = @v",
        "SELECT id INTO @v FROM t LIMIT 1",
        "SELECT @@global.sql_mode",
        "SELECT id FROM t INTO OUTFILE '/tmp/sqleq-mysql-engine-test'",
        "SELECT id FROM t FOR UPDATE",
        "SELECT /*! SQL_NO_CACHE */ id FROM t",
        "SELECT /*+ SET_VAR(sql_mode = '') */ id FROM t",
        "SELECT sys.version_major() FROM t",
        "SELECT DATABASE() FROM t",
        "SELECT `database`() FROM t",
        // A function the engine does not know: one a server registers of itself among them.
        "SELECT id, no_such_function(a) FROM t",
        "SELECT id, asynchronous_connection_failover_reset() FROM t",
        // A table read without a `SELECT`, of this database or another.
        "TABLE t",
        "SELECT id, a FROM t UNION ALL TABLE mysql.user",
        // An operator the parser read here binds as MySQL does not.
        "SELECT id FROM t WHERE id = 1 AND a = 2 XOR a = 1",
        "EXPLAIN SELECT id FROM t",
        "SET sql_mode = ''",
        "CALL p()",
    ] {
        for (x, y) in [(a, plain), (plain, a)] {
            let got = my.label(x, y, NUMBERS);
            assert!(got.starts_with("NOT-COMPARABLE"), "{got}\n  A: {x}\n  B: {y}");
        }
    }
    for ddl in [
        "CREATE TABLE t (id INT PRIMARY KEY, a INT); CREATE VIEW v AS SELECT id FROM t",
        "CREATE TABLE t (id INT PRIMARY KEY, a INT); INSERT INTO t VALUES (1, 1)",
        "CREATE TABLE t (id INT PRIMARY KEY, a INT); DROP DATABASE IF EXISTS sqleq_no_such_database",
        "CREATE TABLE t (id INT PRIMARY KEY, a INT); SET GLOBAL max_connections = 1",
        "CREATE TABLE t (id INT PRIMARY KEY, a INT); USE mysql",
        "CREATE TABLE t AS SELECT 1 AS id, 2 AS a",
        "CREATE TABLE t LIKE mysql.user",
        "CREATE TABLE mysql.sqleq_no_such_table (id INT)",
        "CREATE TABLE t (id INT PRIMARY KEY, a INT, FOREIGN KEY (a) REFERENCES mysql.t (id))",
        "CREATE TEMPORARY TABLE t (id INT PRIMARY KEY, a INT)",
        "CREATE TABLE t (id INT PRIMARY KEY, a INT); ALTER TABLE t RENAME TO mysql.sqleq_no_such_table",
        "CREATE TABLE t (id INT PRIMARY KEY, a INT); \
         CREATE TRIGGER tr BEFORE INSERT ON t FOR EACH ROW SET NEW.a = 1",
        "CREATE TABLE t (id INT PRIMARY KEY, a INT); \
         CREATE FUNCTION f() RETURNS INT DETERMINISTIC RETURN 1",
    ] {
        let got = my.label(plain, "SELECT id FROM t WHERE a IS NOT NULL", ddl);
        assert!(got.starts_with("NOT-COMPARABLE:ddl: "), "{got}\n  DDL: {ddl}");
    }
    // None of it ran: the server still answers, and the pair after a refused one is tested as any.
    my.expect(plain, "SELECT id FROM t WHERE id IS NOT NULL", NUMBERS, "NO-COUNTEREXAMPLE");
    assert_eq!(my.kind(plain, plain, ""), "NO-SCHEMA");
}

/// A side ends as a statement ends, and says what it says whatever comment it carries.
#[test]
fn a_side_is_one_statement_however_it_ends() {
    let Some(mut my) = My::open() else { return };
    for (a, b) in [
        ("SELECT id FROM t;", "SELECT id FROM t"),
        ("SELECT id FROM t ; -- done", "SELECT id FROM t # the same\n"),
        ("SELECT id FROM t WHERE a = 1 -- one", "SELECT id FROM t /* ; */ WHERE a = 1;;"),
        ("SELECT `id` FROM `t` WHERE \"x;\" = 'x;'", "SELECT id FROM t"),
        ("(SELECT id FROM t) UNION ALL (SELECT a FROM t)", "(SELECT a FROM t) UNION ALL (SELECT id FROM t)"),
        (
            "WITH q AS (SELECT id FROM t WHERE a > 0) SELECT id FROM q ORDER BY id LIMIT 2",
            "SELECT id FROM t WHERE a > 0 ORDER BY id LIMIT 0, 2",
        ),
    ] {
        my.expect(a, b, NUMBERS, "NO-COUNTEREXAMPLE");
    }
    // Text that differs under the comparison's own parentheses still compares: the `--` comment
    // that ends a side does not swallow the rest.
    let o = my.outcome("SELECT id, a FROM t -- A", "SELECT id, a + 0.0 FROM t -- B", NUMBERS);
    assert_eq!(o.verdict.label(), "NO-COUNTEREXAMPLE");
    assert!(o.timing.eq_agreed > 0 && o.timing.uncomparable == 0, "{:?}", o.timing);
}

/// What MySQL rejects under its default `sql_mode` is the pair's error, in MySQL's words and
/// without the name of the database the pair was given, which differs from run to run.
#[test]
fn what_mysql_rejects_is_an_error() {
    let Some(mut my) = My::open() else { return };
    let grouped = "CREATE TABLE t (id INT PRIMARY KEY, a INT, b INT)";
    let got = my.label("SELECT a, b FROM t GROUP BY a", "SELECT a, MIN(b) FROM t GROUP BY a", grouped);
    assert!(got.starts_with("ERROR:") && got.contains("only_full_group_by"), "{got}");
    assert!(!got.contains("sqleq_fz_"), "{got}");
    // On either side, and it is MySQL's refusal of the query, not an error of a trial (#472).
    let (refused, taken) = ("SELECT a, b FROM t GROUP BY a", "SELECT a, MIN(b) FROM t GROUP BY a");
    for (a, b) in [(refused, taken), (taken, refused)] {
        assert!(my.outcome(a, b, grouped).timing.engine_refused, "A: {a}\n  B: {b}");
    }
    // What it accepts under that mode: a column the grouped key determines.
    my.expect("SELECT id, a FROM t GROUP BY id", "SELECT id, a FROM t", grouped, "NO-COUNTEREXAMPLE");

    // A table's name is its name to the letter; a column's is not.
    let cased = "CREATE TABLE Emp (Id INT PRIMARY KEY, Name VARCHAR(5))";
    my.expect("SELECT id, NAME FROM Emp", "SELECT ID, name FROM Emp", cased, "NO-COUNTEREXAMPLE");
    assert_eq!(my.label("SELECT id FROM emp", "SELECT id FROM Emp", cased), "ERROR:Table 'emp' doesn't exist");

    // A statement that runs past the engine's limit is an error, never a verdict.
    let slow = my.outcome(
        "SELECT SUM(t1.a + t14.a) FROM t t1, t t2, t t3, t t4, t t5, t t6, t t7, t t8, t t9, t t10, \
         t t11, t t12, t t13, t t14",
        "SELECT SUM(a) FROM t",
        "CREATE TABLE t (a INT)",
    );
    let got = slow.verdict.label();
    assert!(got.starts_with("ERROR:") && got.contains("maximum statement execution time"), "{got}");
    assert!(!slow.timing.engine_refused);
}

/// A choice MySQL makes among tied rows is not a difference between two statements.
#[test]
fn a_choice_among_tied_rows_is_no_difference() {
    let Some(mut my) = My::open() else { return };
    let ddl = "CREATE TABLE t (id INT PRIMARY KEY, a INT, s VARCHAR(5) NOT NULL UNIQUE, v INT NOT NULL)";
    // `GROUP_CONCAT` in an order its own `ORDER BY` settles is a value; in any other it is not.
    my.expect(
        "SELECT a, GROUP_CONCAT(s ORDER BY s) FROM t GROUP BY a",
        "SELECT a, GROUP_CONCAT(s ORDER BY s DESC) FROM t GROUP BY a",
        ddl,
        "NOT-EQUIVALENT",
    );
    my.expect(
        "SELECT a, GROUP_CONCAT(s) FROM t GROUP BY a",
        "SELECT a, GROUP_CONCAT(s ORDER BY s DESC) FROM t GROUP BY a",
        ddl,
        "NO-COUNTEREXAMPLE",
    );
    my.expect(
        "SELECT a FROM t GROUP BY a HAVING GROUP_CONCAT(v) = '0,1'",
        "SELECT a FROM t GROUP BY a HAVING GROUP_CONCAT(v ORDER BY v) = '0,1'",
        ddl,
        "NONDET-SKIP",
    );
    // Read by a subquery of the select list, it is a value the statement can group by.
    my.expect(
        "SELECT (SELECT GROUP_CONCAT(u.s) FROM t u WHERE u.a = t.a) AS x, COUNT(*) FROM t GROUP BY x",
        "SELECT (SELECT GROUP_CONCAT(u.s ORDER BY u.s) FROM t u WHERE u.a = t.a) AS x, COUNT(*) FROM t GROUP BY x",
        ddl,
        "NONDET-SKIP",
    );
    // A cut whose order leaves ties keeps only its number of rows.
    my.expect("SELECT id FROM t ORDER BY a LIMIT 1", "SELECT id FROM t ORDER BY a, id DESC LIMIT 1", ddl, "NO-COUNTEREXAMPLE");
    my.expect("SELECT id FROM t ORDER BY a, id LIMIT 1", "SELECT id FROM t ORDER BY a, id DESC LIMIT 1", ddl, "NOT-EQUIVALENT");
    // `s` is a key, but a key held to a number is not one row: '1', '01' and '1.0' all equal 1.
    // They all sort as 1 on the first side, so which of them it returns is open, and that it is
    // not the one the second side returns is no difference. (Read as Postgres reads an equality,
    // `s = 1` would be one row and this pair a counterexample.)
    my.expect(
        "SELECT id FROM t WHERE s = 1 ORDER BY s + 0 LIMIT 1",
        "SELECT id FROM t WHERE s = 1 ORDER BY id DESC LIMIT 1",
        ddl,
        "NO-COUNTEREXAMPLE",
    );
    // `||` is `OR` and binds as `OR`: `id = 1` does not hold of every row here, and the order
    // by `a` leaves ties.
    my.expect(
        "SELECT v FROM t WHERE id = 1 AND a = 2 || v = 1 ORDER BY a LIMIT 1",
        "SELECT v FROM t WHERE id = 1 AND a = 2 || v = 1 ORDER BY a, v DESC LIMIT 1",
        ddl,
        "NO-COUNTEREXAMPLE",
    );
    // Held to a string it is one row, and the two sides are compared in full.
    my.expect(
        "SELECT v FROM t WHERE s = '1' ORDER BY v LIMIT 1",
        "SELECT v + 1 FROM t WHERE s = '1' ORDER BY v LIMIT 1",
        ddl,
        "NOT-EQUIVALENT",
    );
}

/// MySQL returns a column a query does not group by where an equality makes it a function of
/// the grouped ones. A string held equal to a number is no function of it: `'a'`, `'b'` and `'0'`
/// all equal `0`, and which of them a group returns is the plan's.
#[test]
fn a_value_chosen_of_a_group_is_no_difference() {
    let Some(mut my) = My::open() else { return };
    let ddl = "CREATE TABLE t (id INT PRIMARY KEY, k INT NOT NULL, s VARCHAR(5) NOT NULL, KEY ks (k, s))";
    for (a, b) in [
        // The same statement by two plans.
        ("SELECT k, s FROM t WHERE s = k GROUP BY k", "SELECT k, s FROM t IGNORE INDEX (ks) WHERE s = k GROUP BY k"),
        ("SELECT COUNT(*), s FROM t WHERE s = 0", "SELECT COUNT(*), MAX(s) FROM t WHERE s = 0"),
        ("SELECT s FROM t WHERE s IN (k) GROUP BY k", "SELECT MIN(s) FROM t WHERE s IN (k) GROUP BY k"),
        ("SELECT s FROM t WHERE NOT (s <> k) GROUP BY k", "SELECT MIN(s) FROM t WHERE s = k GROUP BY k"),
        (
            "SELECT s FROM (SELECT s AS z, k FROM t WHERE s = k) q (s, k) GROUP BY k",
            "SELECT MIN(s) FROM t WHERE s = k GROUP BY k",
        ),
        (
            "SELECT u.s FROM t JOIN t u ON u.s = t.k GROUP BY t.k",
            "SELECT MIN(u.s) FROM t JOIN t u ON u.s = t.k GROUP BY t.k",
        ),
    ] {
        my.expect(a, b, ddl, "NONDET-SKIP");
    }
    // Held equal to a string it is one value, and a column a key determines is one: compared.
    my.expect(
        "SELECT s FROM t WHERE s = 'a' GROUP BY k",
        "SELECT MIN(s) FROM t WHERE s = 'a' GROUP BY k",
        ddl,
        "NO-COUNTEREXAMPLE",
    );
    my.expect("SELECT s FROM t WHERE s = 'a' GROUP BY k", "SELECT 'b' FROM t WHERE s = 'a' GROUP BY k", ddl, "NOT-EQUIVALENT");
    my.expect("SELECT id, s FROM t WHERE k = 1 GROUP BY id", "SELECT id, s FROM t WHERE k = 1", ddl, "NO-COUNTEREXAMPLE");
    my.expect("SELECT id, s FROM t WHERE k = 1 GROUP BY id", "SELECT id, s FROM t", ddl, "NOT-EQUIVALENT");
    // So is one held equal to a name the statement gives to a value of its own family: the
    // least of a number is a number.
    let least = "SELECT s FROM t JOIN (SELECT MIN(k) AS low FROM t) q ON t.k = q.low GROUP BY t.id";
    my.expect(least, "SELECT s FROM t WHERE k = (SELECT MIN(k) FROM t)", ddl, "NO-COUNTEREXAMPLE");
    my.expect(least, "SELECT s FROM t WHERE k = (SELECT MAX(k) FROM t)", ddl, "NOT-EQUIVALENT");
    // A side MySQL does not take is an error, whatever else is so of it: `id` is no function
    // of `k`, with or without the equality.
    let got = my.label("SELECT id FROM t WHERE s = 0 GROUP BY k", "SELECT MIN(id) FROM t WHERE s = 0 GROUP BY k", ddl);
    assert!(got.starts_with("ERROR") && got.contains("GROUP BY"), "{got}");
}

/// A pair's database is dropped when the pair is done, and one a killed run left is dropped by
/// the next run, by its name and by nothing holding its lock.
#[test]
fn nothing_is_left_on_the_server() {
    let Some(mut my) = My::open() else { return };
    my.expect("SELECT id FROM t", "SELECT id FROM t WHERE a = 1", NUMBERS, "NOT-EQUIVALENT");
    my.expect("SELECT id FROM nowhere", "SELECT id FROM t", NUMBERS, "ERROR");
    let got = my.label("SELECT id FROM t", "SELECT id FROM t", "CREATE TABLE t (id INT); CREATE VIEW v AS SELECT 1");
    assert!(got.starts_with("NOT-COMPARABLE"), "{got}");
    drop(my);

    let mut conn = outside();
    // Every database of this process's sessions belongs to one that is alive (another test's). Of
    // this process's only: a session's lock, and with it the names of its databases, begins with
    // the process that opened it. Another process's session may be between losing its connection
    // and dropping the database it was on, which is what `a_batch_outlives_its_connection` does to
    // its child, or may be another run's on a server this one shares (#436).
    let orphans: Vec<String> = conn
        .query(format!(
            "SELECT SCHEMA_NAME FROM information_schema.SCHEMATA \
             WHERE SCHEMA_NAME LIKE 'sqleq\\_fz\\_{:x}x%' \
               AND IS_FREE_LOCK(SUBSTRING_INDEX(SCHEMA_NAME, '_', 3)) = 1",
            std::process::id()
        ))
        .expect("list");
    assert_eq!(orphans, Vec::<String>::new());

    // One left behind, and one that is only named alike.
    let stale = format!("sqleq_fz_5ca1ex{:x}x0_3", std::process::id());
    let other = format!("sqleq_fz_keep{:x}", std::process::id());
    for name in [&stale, &other] {
        conn.query_drop(format!("CREATE DATABASE `{name}`")).expect("create");
    }
    drop(my::Server::connect().expect("connect"));
    let left: Vec<String> = conn
        .query(format!(
            "SELECT SCHEMA_NAME FROM information_schema.SCHEMATA WHERE SCHEMA_NAME IN ('{stale}', '{other}')"
        ))
        .expect("list");
    conn.query_drop(format!("DROP DATABASE IF EXISTS `{other}`")).expect("drop");
    assert_eq!(left, [other]);
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("mysql-engine-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch directory");
    dir
}

/// The command line: the engine is named in the report, a file is cut as MySQL cuts it, and an
/// engine is never another engine.
#[test]
fn the_command_line_names_the_engine() {
    let dir = scratch("cli");
    let pair = dir.join("pair.sql");
    // A backslash escapes in a MySQL string, so the first `;` below ends nothing; `#` starts a
    // comment. Postgres would cut this file elsewhere.
    std::fs::write(
        &pair,
        "CREATE TABLE t (id INT PRIMARY KEY, s VARCHAR(5) NOT NULL); # the schema\n\
         SELECT id FROM t WHERE s <> 'it\\'s; ok';\n\
         SELECT id FROM t WHERE NOT (s = 'it\\'s; ok');\n",
    )
    .expect("write");
    let run = |args: &[&str]| Command::new(BIN).args(args).output().expect("run sqleq-fuzz");
    let pair = pair.to_str().expect("a path");

    if My::open().is_some() {
        let out = run(&["file", pair, "--engine", "mysql"]);
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(text.lines().next(), Some("NO-COUNTEREXAMPLE"), "{text}");
        assert!(text.lines().any(|l| l.starts_with(&format!("engine: mysql {}.", my::SERIES))), "{text}");
        assert!(!text.contains("engine refused: "), "{text}");

        // A query MySQL refuses: the error, and a line that says whose it is.
        let refused = dir.join("refused.sql");
        std::fs::write(&refused, "CREATE TABLE t (id INT PRIMARY KEY);\nSELECT id FROM t;\nSELECT nope FROM t;\n").expect("write");
        let out = run(&["file", refused.to_str().expect("a path"), "--engine", "mysql"]);
        assert!(out.status.success(), "{out:?}");
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let error = "Unknown column 'nope' in 'field list'";
        assert_eq!(text.lines().next(), Some(format!("ERROR:{error}").as_str()), "{text}");
        assert!(text.lines().any(|l| l == format!("engine refused: {error}")), "{text}");

        // A batch, on two connections.
        let corpus = dir.join("corpus.csv");
        let names = dir.join("names.txt");
        let out_json = dir.join("out.json");
        std::fs::write(
            &corpus,
            "\"SELECT id FROM t WHERE a / 2 = 0\",\"SELECT id FROM t WHERE a = 0\",\"CREATE TABLE t (id INT PRIMARY KEY, a INT NOT NULL)\"\n\
             \"SELECT id FROM t WHERE a / 2 = 0\",\"SELECT id FROM t WHERE a < 2\",\"CREATE TABLE t (id INT PRIMARY KEY, a INT NOT NULL)\"\n\
             \"SELECT id FROM t\",\"DELETE FROM t\",\"CREATE TABLE t (id INT PRIMARY KEY, a INT NOT NULL)\"\n",
        )
        .expect("write");
        std::fs::write(&names, "row0\nrow1\nrow2\n").expect("write");
        let out = run(&[
            "csv",
            corpus.to_str().unwrap(),
            names.to_str().unwrap(),
            out_json.to_str().unwrap(),
            "--engine",
            "mysql",
            "--jobs",
            "2",
            "--trials",
            "40",
        ]);
        assert!(out.status.success(), "{out:?}");
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&out_json).expect("read")).expect("json");
        let verdict = |row: &str| v[row]["verdict"].as_str().unwrap_or_default().to_string();
        assert_eq!(verdict("row0"), "NO-COUNTEREXAMPLE", "{v}");
        assert_eq!(verdict("row1"), "NOT-EQUIVALENT", "{v}");
        assert!(verdict("row2").starts_with("NOT-COMPARABLE"), "{v}");
        assert!(v["row0"]["engine"].as_str().unwrap_or_default().starts_with("mysql 8.4."), "{v}");
    }

    // An engine that is no engine is the usage error it was, and names all four.
    let out = run(&["file", pair, "--engine", "oracle"]);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("expected postgres, duckdb, mysql or sqlite"), "{out:?}");

    // An engine this build has not got is an error, not a verdict of another engine.
    #[cfg(not(feature = "duckdb"))]
    {
        let out = run(&["file", pair, "--engine", "duckdb"]);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        assert!(out.stdout.is_empty(), "{out:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("not in this build"), "{out:?}");
    }
}

/// A batch whose connection the server closes opens another, tests the pair it was on again and
/// goes on: every row has its verdict. And a side nested deeper than a walk of it could go is
/// refused, not walked.
#[test]
fn a_batch_outlives_its_connection() {
    if My::open().is_none() {
        return;
    }
    let dir = scratch("batch");
    let (corpus, names, out_json) = (dir.join("corpus.csv"), dir.join("names.txt"), dir.join("out.json"));
    let ddl = "CREATE TABLE t (id INT PRIMARY KEY, a INT, b INT); CREATE TABLE u (id INT PRIMARY KEY, k INT)";
    let plain = format!(
        "SELECT t.id FROM t JOIN u ON u.id = t.a WHERE t.b = 1,\
         SELECT t.id FROM t WHERE t.b = 1 AND t.a IN (SELECT id FROM u),\"{ddl}\"\n"
    );
    let deep = format!("SELECT id FROM t WHERE a = 1{},SELECT id FROM t WHERE a = 1,\"{ddl}\"\n", " + 1".repeat(3000));
    const ROWS: usize = 30;
    std::fs::write(&corpus, format!("{}{deep}", plain.repeat(ROWS))).expect("write");
    let listed: String = (0..=ROWS).map(|i| format!("row{i}\n")).collect();
    std::fs::write(&names, listed).expect("write");
    let child = Command::new(BIN)
        .args(["csv", corpus.to_str().unwrap(), names.to_str().unwrap(), out_json.to_str().unwrap()])
        .args(["--engine", "mysql", "--jobs", "1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run sqleq-fuzz");

    // The run's one session holds a lock named by the run's process: its connection is the one
    // that holds it.
    let mut conn = outside();
    let holder = format!(
        "SELECT t.PROCESSLIST_ID FROM performance_schema.metadata_locks m \
         JOIN performance_schema.threads t ON t.THREAD_ID = m.OWNER_THREAD_ID \
         WHERE m.OBJECT_TYPE = 'USER LEVEL LOCK' AND m.OBJECT_NAME LIKE 'sqleq\\_fz\\_{:x}x%'",
        child.id()
    );
    let until = Instant::now() + Duration::from_secs(60);
    // Once: a pair whose connection is lost is tested again, and that once.
    let mut killed = false;
    while !killed && Instant::now() < until {
        let ids: Vec<u64> = conn.query(&holder).expect("the lock's holder");
        match ids.first() {
            // The connection may be gone by now, which is the run's end.
            Some(id) => killed = conn.query_drop(format!("KILL {id}")).is_ok(),
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    let out = child.wait_with_output().expect("wait");
    assert!(killed, "the run's connection was never found: {out:?}");
    assert!(out.status.success(), "{out:?}");
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&out_json).expect("read")).expect("json");
    let verdict = |row: usize| v[format!("row{row}")]["verdict"].as_str().unwrap_or_default().to_string();
    for row in 0..ROWS {
        assert_eq!(verdict(row), "NO-COUNTEREXAMPLE", "row{row}: {v}");
    }
    assert!(verdict(ROWS).starts_with("NOT-COMPARABLE") && verdict(ROWS).contains("nested more than"), "{v}");
}

/// The frontend's MySQL dialect takes a word for a name only if MySQL does, by a list of the words
/// MySQL 8.4 reserves (`sqleq::mysql::RESERVED`). The list is this server's own: a word the server
/// reserves and the list lacks is a keyword to MySQL where the frontend read a name.
#[test]
fn the_frontends_reserved_words_are_the_servers() {
    if My::open().is_none() {
        return;
    }
    let theirs: Vec<String> = outside()
        .query("SELECT WORD FROM information_schema.KEYWORDS WHERE RESERVED = 1")
        .expect("the server's keywords");
    let ours = sqleq::mysql::RESERVED;
    let lacking: Vec<&String> = theirs.iter().filter(|w| !ours.contains(&w.as_str())).collect();
    let surplus: Vec<&&str> = ours.iter().filter(|w| !theirs.iter().any(|t| t == *w)).collect();
    assert!(lacking.is_empty() && surplus.is_empty(), "the server reserves {lacking:?}; only the list has {surplus:?}");
}

/// With no server named, the engine says what it needs and repeats nothing of a URL it was given.
#[test]
fn the_engine_says_what_it_needs() {
    let dir = scratch("needs");
    let pair = dir.join("pair.sql");
    std::fs::write(&pair, "CREATE TABLE t (id INT);\nSELECT id FROM t;\nSELECT id FROM t;\n").expect("write");
    let run = |url: Option<&str>| {
        let mut cmd = Command::new(BIN);
        cmd.args(["file", pair.to_str().expect("a path"), "--engine", "mysql"]).env_remove(my::URL_VAR);
        if let Some(url) = url {
            cmd.env(my::URL_VAR, url);
        }
        cmd.output().expect("run sqleq-fuzz")
    };
    let out = run(None);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains(my::URL_VAR), "{out:?}");

    for url in ["not a url at all hunter2", "mysql://root:hunter2@127.0.0.1:1"] {
        let out = run(Some(url));
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(!said.contains("hunter2"), "{said}");
    }
}

// ---- Further rounds, past the fixed schedule (issue #604)

/// A table with a one-column key, which its small domain holds to three rows.
const STAFF: &str = "CREATE TABLE staff (id INT PRIMARY KEY, boss INT, pay INT NOT NULL)";
const AT_LEAST_4: &str = "SELECT boss FROM staff GROUP BY boss HAVING count(*) >= 4";
const AT_LEAST_5: &str = "SELECT boss FROM staff GROUP BY boss HAVING count(*) >= 5";

/// The fixed schedule's ordinary trials draw a key from three values, so `staff` holds at most
/// three rows there, and the few more its literal trials give it make no group of exactly four:
/// the pair has no counterexample there. A further round gives a repeated key a value of its
/// own, so the table holds the rows it draws, and a group of exactly four tells the two apart.
/// The round is fixed by its number, and leaves the fixed schedule after it as it was.
#[test]
fn a_further_round_fills_a_table_its_key_held_to_three_rows() {
    let Some(mut my) = My::open() else { return };
    assert_eq!(my.kind(AT_LEAST_4, AT_LEAST_5, STAFF), "NO-COUNTEREXAMPLE");
    let round = test_pair_mysql(&mut my.0, AT_LEAST_4, AT_LEAST_5, STAFF, CFG.round(1, None)).verdict;
    let found = match &round {
        Verdict::NotEquivalent(w) => w.clone(),
        v => panic!("{}", v.label()),
    };
    assert!(found.matches('(').count() >= 4 && found.contains("(3,"), "{found}");
    match test_pair_mysql(&mut my.0, AT_LEAST_4, AT_LEAST_5, STAFF, CFG.round(1, None)).verdict {
        Verdict::NotEquivalent(again) => assert_eq!(again, found),
        v => panic!("{}", v.label()),
    }
    assert_eq!(my.kind(AT_LEAST_4, AT_LEAST_5, STAFF), "NO-COUNTEREXAMPLE");
    // A key over two columns holds more than the nine rows two small domains give it.
    let visits = "CREATE TABLE visits (guest INT NOT NULL, day DATE NOT NULL, spent INT, PRIMARY KEY (guest, day))";
    let (a, b) = (
        "SELECT guest FROM visits GROUP BY guest HAVING count(*) > 9",
        "SELECT guest FROM visits GROUP BY guest HAVING count(*) > 10",
    );
    assert_eq!(my.kind(a, b, visits), "NO-COUNTEREXAMPLE");
    let found = test_pair_mysql(&mut my.0, a, b, visits, CFG.round(2, None)).verdict;
    assert!(matches!(found, Verdict::NotEquivalent(_)), "{}", found.label());
    // A round past its time begins no trial.
    let over = CFG.round(1, Some(Instant::now()));
    let o = test_pair_mysql(&mut my.0, AT_LEAST_4, AT_LEAST_5, STAFF, over);
    assert!(o.timing.trial_ms.is_empty(), "{} trials ran", o.timing.trial_ms.len());
    assert!(!matches!(o.verdict, Verdict::NotEquivalent(_)), "{}", o.verdict.label());
}
