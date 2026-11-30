// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! A row is never lowered as a scalar (issue #323).
//!
//! `r IS NULL` holds of a row where every field is NULL, and `r IS NOT NULL` where none is, so
//! over `(1, NULL)` both are false, and neither is the negation of the other. `count(r)` counts a
//! row whose fields are all NULL, `COALESCE(r, s)` returns it, and `r IS NOT DISTINCT FROM NULL` is
//! false of it. The provers read each as they do for a scalar, and a row reached them as one by
//! four roads:
//!
//! * `ROW(a, b)`, which the parser reads as a call of a function named `ROW`. It is now the tuple
//!   `(a, b)` is, which the lowering reads in `=`, `<>` and `IN` against another row and refuses
//!   everywhere else;
//! * a column of a composite type the DDL creates, of a table's own row type, of a domain over one
//!   or of an array of one, which was a value of a type the frontend does not know;
//! * a cast to such a type;
//! * a function that returns a row, `jsonb_populate_record` say.
//!
//! These pin the frontend and run no prover; the pairs in `tests/pairs/types/` run the issue's.

use sqleq::{lower_with, reflexive, CatalogSource, FrontendError};

const T: &str = r#"create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "b" INTEGER, "j" JSONB);"#;

/// `t` with two columns of the composite type `pt`.
const P: &str = r#"create type "pt" as ("x" INTEGER, "y" INTEGER);
create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "b" INTEGER, "c" "pt", "d" "pt", "j" JSONB);"#;

fn lowered(ddl: &str, q0: &str, q1: &str, source: CatalogSource) -> Result<serde_json::Value, FrontendError> {
    lower_with(&format!("{ddl}\n{q0};\n{q1};"), source)
}

/// Refused as unsupported, for a reason that holds `needle`, in each of `sources`.
fn refused_in(sources: &[CatalogSource], ddl: &str, q0: &str, q1: &str, needle: &str) {
    for &source in sources {
        match lowered(ddl, q0, q1, source) {
            Err(FrontendError::Unsupported(m)) => {
                assert!(m.contains(needle), "{source:?}: refused for {m:?}, not {needle:?}\n  {q0}\n  {q1}")
            }
            Err(e) => panic!("{source:?}: expected an unsupported refusal, got {e}\n  {q0}\n  {q1}"),
            Ok(_) => panic!("{source:?}: expected a refusal, but it lowered\n  {q0}\n  {q1}"),
        }
    }
}

const EVERY: [CatalogSource; 3] = [CatalogSource::Declared, CatalogSource::InferredSeeded, CatalogSource::Inferred];
/// The modes that read the DDL, which is what says a type is a row type.
const WITH_DDL: [CatalogSource; 2] = [CatalogSource::Declared, CatalogSource::InferredSeeded];

const ONE_VALUE: &str = "where the frontend reads one value";
const A_ROW: &str = "a row value";

fn sel(pred: &str) -> String {
    format!(r#"SELECT "id" FROM "t" WHERE {pred}"#)
}

#[test]
fn a_null_test_of_a_row_constructor_is_refused() {
    for row in [r#"ROW("a", "b")"#, r#"row("a", "b")"#, r#"("a", "b")"#, r#"ROW("a", "b", "id")"#] {
        // The issue's pair: over `(1, NULL)` A is false and B is true.
        refused_in(&EVERY, T, &sel(&format!("{row} IS NOT NULL")), &sel(&format!("NOT ({row} IS NULL)")), ONE_VALUE);
        refused_in(&EVERY, T, &sel(&format!("{row} IS NULL")), &sel(r#""a" IS NULL AND "b" IS NULL"#), ONE_VALUE);
        refused_in(
            &EVERY,
            T,
            &sel(&format!("{row} IS NOT DISTINCT FROM NULL")),
            &sel(&format!("{row} IS NULL")),
            ONE_VALUE,
        );
    }
}

#[test]
fn a_row_constructor_is_refused_wherever_a_scalar_is_read() {
    let row = r#"ROW("a", "b")"#;
    for (q0, q1) in [
        // `count` counts a row whose fields are all NULL.
        (format!(r#"SELECT count({row}) FROM "t""#), r#"SELECT count(*) FROM "t""#.to_string()),
        (format!(r#"SELECT count(DISTINCT {row}) FROM "t""#), r#"SELECT count(*) FROM "t""#.to_string()),
        // `COALESCE` returns it.
        (sel(&format!("COALESCE({row}, ROW(1, 2)) IS NULL")), sel(r#""a" IS NULL AND "b" IS NULL"#)),
        // Through a column of a subquery.
        (
            format!(r#"SELECT "id" FROM (SELECT "id", {row} AS "x" FROM "t") AS "s" WHERE "x" IS NOT NULL"#),
            format!(r#"SELECT "id" FROM (SELECT "id", {row} AS "x" FROM "t") AS "s" WHERE NOT ("x" IS NULL)"#),
        ),
        // As an output.
        (format!(r#"SELECT {row} FROM "t""#), r#"SELECT "a" FROM "t""#.to_string()),
    ] {
        refused_in(&EVERY, T, &q0, &q1, ONE_VALUE);
    }
}

/// A row that is the operand of a cast is read by nothing as a row: the cast takes it whole. It is
/// the function of its fields a `ROW(..)` call was, so `md5(ROW(a, b)::text)`, the hash of a row,
/// still lowers, and two spellings of it are one plan.
#[test]
fn a_row_under_a_cast_is_a_function_of_its_fields() {
    for source in EVERY {
        let (q0, q1) = (
            r#"SELECT "id", md5(ROW("a", "b")::text) FROM "t""#,
            r#"SELECT "id", md5(row ( "a","b" )::text) FROM "t""#,
        );
        let v = lowered(T, q0, q1, source).unwrap_or_else(|e| panic!("{source:?}: {e}"));
        assert_eq!(v["queries"][0], v["queries"][1], "{source:?}");
    }
    // Its fields still decide it: another row is another value.
    let v = lowered(
        T,
        r#"SELECT "id", md5(ROW("a", "b")::text) FROM "t""#,
        r#"SELECT "id", md5(ROW("b", "a")::text) FROM "t""#,
        CatalogSource::Declared,
    );
    assert!(!matches!(v, Ok(ref v) if v["queries"][0] == v["queries"][1]));
    // A cast to a row type of the DDL's is refused whatever its operand.
    refused_in(&WITH_DDL, P, &sel(r#"ROW("a", "b")::"pt" IS NOT NULL"#), &sel(r#"NOT (ROW("a", "b")::"pt" IS NULL)"#), "a row type");
    // And a tuple written without the keyword is as it was: refused under a cast.
    refused_in(&EVERY, T, &sel(r#"("a", "b")::text IS NULL"#), &sel(r#""a" IS NULL"#), "");
}

#[test]
fn a_row_call_that_is_no_row_of_two_fields_is_refused() {
    let why = "does not read as a row of two fields or more";
    for call in [r#"ROW("a")"#, r#""row"("a", "b")"#] {
        refused_in(&EVERY, T, &sel(&format!("{call} IS NOT NULL")), &sel(&format!("NOT ({call} IS NULL)")), why);
    }
    // With no field, or with a table's, it is refused sooner in the modes that infer types.
    for call in [r#"ROW()"#, r#"ROW("t".*)"#] {
        refused_in(&EVERY, T, &sel(&format!("{call} IS NOT NULL")), &sel(&format!("NOT ({call} IS NULL)")), "");
    }
}

/// What the lowering does read of a row: `=`, `<>` and `IN` against another, field by field, which
/// is what Postgres computes, a NULL field included.
#[test]
fn a_row_comparison_is_the_comparison_of_its_fields() {
    for (q0, q1) in [
        (sel(r#"ROW("a", "b") = ROW(1, 2)"#), sel(r#"("a", "b") = (1, 2)"#)),
        (sel(r#"ROW("a", "b") = ROW(1, 2)"#), sel(r#""a" = 1 AND "b" = 2"#)),
        (sel(r#"ROW("a", "b") <> ROW(1, 2)"#), sel(r#"NOT ("a" = 1 AND "b" = 2)"#)),
        (sel(r#"ROW("a", "b") IN (ROW(1, 2), ROW(3, 4))"#), sel(r#"("a", "b") IN ((1, 2), (3, 4))"#)),
    ] {
        for source in EVERY {
            let v = lowered(T, &q0, &q1, source).unwrap_or_else(|e| panic!("{source:?}: {e}\n  {q0}\n  {q1}"));
            assert_eq!(v["queries"][0], v["queries"][1], "{source:?}: one plan\n  {q0}\n  {q1}");
        }
    }
    // The orderings are lexicographic, and refused as before.
    refused_in(&EVERY, T, &sel(r#"ROW("a", "b") < ROW(1, 2)"#), &sel(r#""a" < 1"#), "row comparison");
}

#[test]
fn a_column_of_a_row_type_is_a_row() {
    for (q0, q1) in [
        (sel(r#""c" IS NOT NULL"#), sel(r#"NOT ("c" IS NULL)"#)),
        (r#"SELECT count("c") FROM "t""#.to_string(), r#"SELECT count(*) FROM "t" WHERE "c" IS NOT NULL"#.to_string()),
        (sel(r#"COALESCE("c", "d") IS NULL"#), sel(r#""c" IS NULL AND "d" IS NULL"#)),
        (sel(r#""c" IS NOT DISTINCT FROM NULL"#), sel(r#""c" IS NULL"#)),
        // Read at all, by two queries that differ.
        (r#"SELECT "c" FROM "t" WHERE "a" > 1"#.to_string(), r#"SELECT "c" FROM "t" WHERE 1 < "a""#.to_string()),
    ] {
        refused_in(&WITH_DDL, P, &q0, &q1, A_ROW);
    }
    // An array of one, a domain over one, and a table's own row type.
    let (not_null, negated) = (r#"SELECT "id" FROM "t" WHERE "c" IS NOT NULL"#, r#"SELECT "id" FROM "t" WHERE NOT ("c" IS NULL)"#);
    for ddl in [
        r#"create type "pt" as ("x" INTEGER, "y" INTEGER); create table "t" ("id" INTEGER PRIMARY KEY, "c" "pt"[]);"#,
        r#"create type "pt" as ("x" INTEGER, "y" INTEGER); create domain "dp" as "pt"; create table "t" ("id" INTEGER PRIMARY KEY, "c" "dp");"#,
        r#"create table "u" ("k" INTEGER, "v" TEXT); create table "t" ("id" INTEGER PRIMARY KEY, "c" "u");"#,
        r#"create type public.pt as (x integer, y integer); create table "t" ("id" INTEGER PRIMARY KEY, "c" public.pt);"#,
    ] {
        refused_in(&WITH_DDL, ddl, not_null, negated, A_ROW);
    }
}

#[test]
fn a_column_of_a_row_type_no_query_reads_costs_nothing() {
    for source in WITH_DDL {
        if let Err(e) = lowered(P, &sel(r#""a" > 1 AND "b" > 2"#), &sel(r#""b" > 2 AND "a" > 1"#), source) {
            panic!("{source:?}: expected it to lower, got {e}");
        }
    }
}

#[test]
fn a_type_that_is_no_row_type_is_still_a_value() {
    // An enum, a range and a domain over a scalar are created by the same statement, and are not rows.
    for ddl in [
        r#"create type "mood" as enum ('sad', 'ok'); create table "t" ("id" INTEGER PRIMARY KEY, "c" "mood");"#,
        r#"create domain "posint" as integer check (value > 0); create table "t" ("id" INTEGER PRIMARY KEY, "c" "posint");"#,
        r#"create table "t" ("id" INTEGER PRIMARY KEY, "c" uuid);"#,
    ] {
        for source in WITH_DDL {
            if let Err(e) = lowered(ddl, &sel(r#""c" IS NOT NULL"#), &sel(r#"NOT ("c" IS NULL)"#), source) {
                panic!("{source:?}: expected it to lower, got {e}\n  {ddl}");
            }
        }
    }
}

#[test]
fn a_cast_to_a_row_type_is_refused() {
    let why = "a row type";
    for cast in [r#"'(1,)'::"pt""#, r#"CAST('(1,)' AS "pt")"#, r#"$1::"pt""#, r#"NULL::"pt""#, r#"'{}'::"pt"[]"#] {
        refused_in(&[CatalogSource::InferredSeeded], P, &sel(&format!("{cast} IS NOT NULL")), &sel(&format!("NOT ({cast} IS NULL)")), why);
    }
    refused_in(&WITH_DDL, P, &sel(r#"'(1,)'::"pt" IS NOT NULL"#), &sel(r#"NOT ('(1,)'::"pt" IS NULL)"#), why);
    // A table's row type, and the pseudo-type of a row with none.
    refused_in(&WITH_DDL, T, &sel(r#"NULL::"t" IS NOT NULL"#), &sel(r#"NOT (NULL::"t" IS NULL)"#), why);
}

#[test]
fn a_function_that_returns_a_row_is_refused() {
    for call in [r#"json_to_record("j"::json)"#, r#"pg_input_error_info('x', 'integer')"#, r#"pg_catalog.pg_split_walfile_name('x')"#] {
        refused_in(&WITH_DDL, T, &sel(&format!("{call} IS NOT NULL")), &sel(&format!("NOT ({call} IS NULL)")), A_ROW);
    }
}

#[test]
fn a_function_declared_to_return_a_row_type_returns_a_row() {
    let (q0, q1) = (sel(r#"f("a") IS NOT NULL"#), sel(r#"NOT (f("a") IS NULL)"#));
    for ret in ["pt", "\"pt\"", "record", "pt[]"] {
        let ddl = format!("declare scalar function f(int) returns {ret};\n{P}");
        refused_in(&WITH_DDL, &ddl, &q0, &q1, A_ROW);
    }
    // One declared to return a scalar is a function like any other.
    let ddl = format!("declare scalar function f(int) returns integer;\n{P}");
    for source in WITH_DDL {
        if let Err(e) = lowered(&ddl, &q0, &q1, source) {
            panic!("{source:?}: expected it to lower, got {e}");
        }
    }
}

/// [`reflexive`] compares the two sides as written, and a query is itself whatever it tests.
#[test]
fn one_query_is_still_itself() {
    let pair = |q0: &str, q1: &str| format!("{T}\n{q0};\n{q1};");
    let q = sel(r#"ROW("a", "b") IS NOT NULL"#);
    assert!(reflexive(&pair(&q, &q)));
    assert!(!reflexive(&pair(&q, &sel(r#"NOT (ROW("a", "b") IS NULL)"#))));
    // The two spellings of one row are one query.
    assert!(reflexive(&pair(&q, &sel(r#"("a", "b") IS NOT NULL"#))));
}
