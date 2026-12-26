// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! A call or an `ORDER BY` key that changes how many rows a query returns is never lowered as one
//! that does not (issue #322).
//!
//! A function nobody declared is an uninterpreted scalar: one value for each row. A set-returning
//! function returns a row for each value it yields, so a query that calls one in an expression is
//! refused. The list of them was fourteen names, and `regexp_matches`, `string_to_table`,
//! `json_each` and `json_object_keys` were scalars. It is now every such function of PostgreSQL 17
//! and of the extensions it ships ([`SET_RETURNING_FUNCTIONS`]).
//!
//! And a call was refused only where the lowering read it. An `ORDER BY` nothing takes a slice of
//! is not read: `strip_dead_order_by` erases it before the lowering, and before [`reflexive`]
//! compares the two sides. So `ORDER BY unnest(a)` was no `ORDER BY`, and so was `ORDER BY
//! count(*)`, which makes a query with no other aggregate one row.
//!
//! These pin the frontend and run no prover; the pairs in `tests/pairs/refusals/` run the issue's.

use sqleq::{is_set_returning, lower_with, reflexive, CatalogSource, FrontendError, SET_RETURNING_FUNCTIONS};

const T: &str = r#"create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "s" TEXT, "ta" INTEGER[], "j" JSONB);
create table "u" ("k" INTEGER);"#;

fn lowered(q0: &str, q1: &str, source: CatalogSource) -> Result<serde_json::Value, FrontendError> {
    lower_with(&format!("{T}\n{q0};\n{q1};"), source)
}

/// Refused as unsupported, for a reason that holds `needle`, in every catalog mode.
fn refused(q0: &str, q1: &str, needle: &str) {
    for source in [CatalogSource::Declared, CatalogSource::InferredSeeded, CatalogSource::Inferred] {
        match lowered(q0, q1, source) {
            Err(FrontendError::Unsupported(m)) => {
                assert!(m.contains(needle), "{source:?}: refused for {m:?}, not {needle:?}\n  {q0}\n  {q1}")
            }
            Err(e) => panic!("{source:?}: expected an unsupported refusal, got {e}\n  {q0}\n  {q1}"),
            Ok(_) => panic!("{source:?}: expected a refusal, but it lowered\n  {q0}\n  {q1}"),
        }
    }
}

const SCALAR: &str = "in scalar position";

#[test]
fn the_list_is_spelled_as_postgres_spells_it_and_sorted() {
    for f in SET_RETURNING_FUNCTIONS {
        assert_eq!(*f, f.to_lowercase(), "{f} is lowercase");
    }
    assert!(SET_RETURNING_FUNCTIONS.windows(2).all(|w| w[0] < w[1]), "sorted, without duplicates");
}

#[test]
fn a_name_matches_in_any_case() {
    for f in ["unnest", "UNNEST", "Regexp_Matches", "string_to_table", "json_each", "jsonb_object_keys", "each", "explode"] {
        assert!(is_set_returning(f), "{f}");
    }
    // Scalars that sit beside them: an array, a document, one match.
    for f in ["regexp_match", "string_to_array", "jsonb_build_object", "array_agg", "cardinality", "generate"] {
        assert!(!is_set_returning(f), "{f}");
    }
}

#[test]
fn a_set_returning_function_the_old_list_did_not_name_is_refused() {
    for call in [
        r#"regexp_matches("s", 'a', 'g')"#,
        r#"string_to_table("s", ',')"#,
        r#"json_object_keys("j"::json)"#,
        r#"jsonb_object_keys("j")"#,
        r#"jsonb_each("j")"#,
        r#"jsonb_path_query("j", '$.a')"#,
        r#"pg_catalog.regexp_matches("s", 'a')"#,
    ] {
        // In the select list, as the argument of another call, in an `EXISTS`, which has no row
        // where the function returns none, and under an aggregate's subquery.
        refused(&format!(r#"SELECT {call} FROM "t""#), r#"SELECT "s" FROM "t""#, SCALAR);
        refused(
            &format!(r#"SELECT "id" FROM "t" WHERE EXISTS (SELECT {call})"#),
            r#"SELECT "id" FROM "t""#,
            SCALAR,
        );
        refused(&format!(r#"SELECT upper({call}::text) FROM "t""#), r#"SELECT "s" FROM "t""#, SCALAR);
        refused(
            &format!(r#"SELECT (SELECT count(*) FROM (SELECT {call} FROM "t") AS "x")"#),
            r#"SELECT (SELECT count(*) FROM "t")"#,
            SCALAR,
        );
    }
}

#[test]
fn a_set_returning_call_the_lowering_does_not_read_is_refused() {
    // An `ORDER BY` nothing takes a slice of is dropped, and this one returns a row for each element.
    refused(r#"SELECT "a" FROM "t" ORDER BY unnest("ta")"#, r#"SELECT "a" FROM "t""#, SCALAR);
    refused(
        r#"SELECT "a" FROM "t" ORDER BY regexp_matches("s", 'a', 'g')"#,
        r#"SELECT "a" FROM "t""#,
        SCALAR,
    );
    // Both sides alike are one plan, which ignored the call on both: refused all the same.
    refused(
        r#"SELECT "a" FROM "t" ORDER BY unnest("ta")"#,
        r#"SELECT "a" FROM "t" ORDER BY unnest("ta")"#,
        SCALAR,
    );
}

#[test]
fn an_aggregate_in_the_order_by_of_a_query_with_no_other_is_refused() {
    let why = "in a query with no other";
    let plain = r#"SELECT 1 FROM "t" WHERE "a" > 0"#;
    for key in [r#"count(*)"#, r#"sum("a") DESC"#, r#"coalesce(max("a"), 0)"#, r#"string_agg("s", ',')"#] {
        refused(&format!("{plain} ORDER BY {key}"), plain, why);
    }
    // In a derived table too, whose `ORDER BY` is no part of the plan as the outermost one is not.
    refused(
        &format!(r#"SELECT count(*) FROM ({plain} ORDER BY count(*)) AS "x""#),
        &format!(r#"SELECT count(*) FROM ({plain}) AS "x""#),
        why,
    );
}

/// An `ORDER BY` that only orders changes no row, so the plan is the one of the query without it.
/// The two results are still two lists, and the plan says the ordering is on one side only (issue
/// #474).
#[test]
fn an_order_by_that_only_orders_is_no_part_of_the_plan() {
    let one_side = Some(sqleq::Order::Unordered(sqleq::Unordered::OneSide));
    for (q0, q1) in [
        // The query aggregates already: the key orders its groups.
        (
            r#"SELECT "a", count(*) FROM "t" GROUP BY "a" ORDER BY count(*) DESC"#,
            r#"SELECT "a", count(*) FROM "t" GROUP BY "a""#,
        ),
        (r#"SELECT count(*) FROM "t" ORDER BY sum("a")"#, r#"SELECT count(*) FROM "t""#),
        (
            r#"SELECT "a" FROM "t" GROUP BY "a" HAVING count(*) > 1 ORDER BY max("id")"#,
            r#"SELECT "a" FROM "t" GROUP BY "a" HAVING count(*) > 1"#,
        ),
        // An aggregate in a subquery of the key is that subquery's.
        (
            r#"SELECT "a" FROM "t" ORDER BY (SELECT count(*) FROM "u")"#,
            r#"SELECT "a" FROM "t""#,
        ),
        // A window function is no aggregate, and a scalar call no set.
        (r#"SELECT "a" FROM "t" ORDER BY row_number() OVER (ORDER BY "id")"#, r#"SELECT "a" FROM "t""#),
        (r#"SELECT "a" FROM "t" ORDER BY upper("s"), abs("a")"#, r#"SELECT "a" FROM "t""#),
    ] {
        for source in [CatalogSource::Declared, CatalogSource::InferredSeeded] {
            let v = lowered(q0, q1, source).unwrap_or_else(|e| panic!("{source:?}: {e}\n  {q0}\n  {q1}"));
            assert_eq!(v["queries"][0], v["queries"][1], "{source:?}: one plan\n  {q0}\n  {q1}");
            assert_eq!(sqleq::Order::of_plan(&v), one_side, "{source:?}: the finding\n  {q0}\n  {q1}");
        }
    }
}

/// The one shape the frontend reads a set-returning call in, which `unnest_in_to_any` rewrites
/// before the trees are asked.
#[test]
fn the_unnest_the_frontend_rewrites_still_lowers() {
    let (q0, q1) = (
        r#"SELECT "id" FROM "t" WHERE "a" IN (SELECT unnest($1::int[]))"#,
        r#"SELECT "id" FROM "t" WHERE "a" = ANY($1::int[])"#,
    );
    let v = lowered(q0, q1, CatalogSource::InferredSeeded).unwrap_or_else(|e| panic!("expected it to lower, got {e}"));
    assert_eq!(v["queries"][0], v["queries"][1]);
}

/// [`reflexive`] compares the two sides after the same strips, with nothing lowered behind it.
#[test]
fn a_row_changing_order_by_is_not_erased_before_the_sides_are_compared() {
    let pair = |q0: &str, q1: &str| format!("{T}\n{q0};\n{q1};");
    assert!(!reflexive(&pair(r#"SELECT "a" FROM "t" ORDER BY unnest("ta")"#, r#"SELECT "a" FROM "t""#)));
    assert!(!reflexive(&pair(r#"SELECT 1 FROM "t" ORDER BY count(*)"#, r#"SELECT 1 FROM "t""#)));
    assert!(!reflexive(&pair(
        r#"SELECT 1 FROM "t" ORDER BY count(*)"#,
        r#"SELECT 1 FROM "t" ORDER BY sum("a")"#
    )));
    // One query is itself, whatever its `ORDER BY` does.
    assert!(reflexive(&pair(r#"SELECT 1 FROM "t" ORDER BY count(*)"#, r#"SELECT 1 FROM "t" ORDER BY count(*)"#)));
    // And an `ORDER BY` that only orders is erased as before.
    assert!(reflexive(&pair(r#"SELECT "a" FROM "t" ORDER BY "a""#, r#"SELECT "a" FROM "t""#)));
    assert!(reflexive(&pair(
        r#"SELECT "a", count(*) FROM "t" GROUP BY "a" ORDER BY count(*)"#,
        r#"SELECT "a", count(*) FROM "t" GROUP BY "a""#
    )));
}
