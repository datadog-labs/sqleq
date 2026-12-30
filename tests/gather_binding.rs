// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The gather rule as a binding the frontend lowers a pair under, where a caller asks for it
//! (`sqleq::gathering`).
//!
//! An `INSERT … VALUES` against an `INSERT` over `unnest` of parameters wants a value and an array
//! at one `$N`, and is refused. Under the rule the `unnest` side's array `$j` is column `j` of the
//! `VALUES` rows, so the call of `unnest` is those rows, and the pair is one `$N` means one thing
//! in. These pin what the frontend binds, what it writes in the plan, and what it leaves refused;
//! they run no prover. The pairs in `tests/pairs/insert_unnest/` run every axis.

use serde_json::Value;
use sqleq::{gathering, lower_with, lower_with_dialect, CatalogSource, Dialect, FrontendError};

const T: &str = "CREATE TABLE t (a integer, b text);";
const ROWS: &str = "INSERT INTO t (a, b) VALUES ($1, $2), ($3, $4)";
const STAR: &str = "INSERT INTO t (a, b) SELECT * FROM unnest($1::integer[], $2::text[])";

fn pair(ddl: &str, a: &str, b: &str) -> String {
    format!("{ddl}\n{a};\n{b};")
}

/// The plan of the pair under the rule.
fn bound(ddl: &str, a: &str, b: &str) -> Value {
    let _asked = gathering();
    match lower_with(&pair(ddl, a, b), CatalogSource::InferredSeeded) {
        Ok(v) => v,
        Err(e) => panic!("expected the rule to bind the pair, got {e}\n  {a}\n  {b}"),
    }
}

/// The refusal of a pair the rule does not bind, asked for or not.
fn refusal(ddl: &str, a: &str, b: &str, asked: bool) -> String {
    let _asked = asked.then(gathering);
    match lower_with(&pair(ddl, a, b), CatalogSource::InferredSeeded) {
        Err(FrontendError::ParameterMisaligned(m)) => m,
        Err(e) => panic!("expected a parameter-misaligned refusal, got {e}\n  {a}\n  {b}"),
        Ok(_) => panic!("expected a refusal, but it lowered\n  {a}\n  {b}"),
    }
}

/// Refused under the rule, for a reason that holds `why`.
fn unbound(ddl: &str, a: &str, b: &str, why: &str) {
    let m = refusal(ddl, a, b, true);
    assert!(m.starts_with("shape:"), "the refusal is no longer the shape's: {m}");
    let (_, rule) = m.split_once("under the gather rule, ").unwrap_or_else(|| panic!("no word of the rule in {m:?}"));
    assert!(rule.contains(why), "refused for {rule:?}, not {why:?}\n  {a}\n  {b}");
}

#[test]
fn a_pair_of_the_rules_shape_is_refused_unless_the_caller_asks() {
    let plain = refusal(T, ROWS, STAR, false);
    assert!(plain.starts_with("shape:"), "{plain}");
    assert!(!plain.contains("gather rule"), "a caller that did not ask is told of the rule: {plain}");
    let v = bound(T, ROWS, STAR);
    assert_eq!(v["binding"], "gather");
    // The guard ends with its scope, and one inside another leaves the outer one standing.
    assert!(!refusal(T, ROWS, STAR, false).contains("gather rule"));
    let _outer = gathering();
    drop(gathering());
    assert!(lower_with(&pair(T, ROWS, STAR), CatalogSource::InferredSeeded).is_ok());
}

#[test]
fn a_pair_the_rule_does_not_apply_to_is_lowered_as_ever() {
    let (a, b) = ("INSERT INTO t (a, b) VALUES ($1, $2)", "INSERT INTO t (b, a) VALUES ($2, $1)");
    let plain = lower_with(&pair(T, a, b), CatalogSource::InferredSeeded).unwrap();
    let v = bound(T, a, b);
    assert!(v.get("binding").is_none(), "a plan lowered with $N bound alike names a binding: {v}");
    assert_eq!(v, plain);
    let (q0, q1) = ("SELECT a FROM t WHERE a > $1", "SELECT a FROM t WHERE $1 < a");
    assert!(bound(T, q0, q1).get("binding").is_none());
}

#[test]
fn select_star_of_the_call_is_the_values_list_itself() {
    // In either order, in each spelling of the call and of the cells.
    for (a, b) in [
        (ROWS, STAR),
        (STAR, ROWS),
        (ROWS, "INSERT INTO t (a, b) SELECT * FROM UNNEST(CAST($1 AS INT[]), CAST($2 AS TEXT[]))"),
        ("INSERT INTO t (a, b) VALUES ($1::int4, $2), (NULL, $4::text), ($3, NULL)", STAR),
        (ROWS, "INSERT INTO t (a, b) SELECT * FROM unnest($1::integer[], $2::text[]) AS u (x, y)"),
    ] {
        let v = bound(T, a, b);
        assert_eq!(v["binding"], "gather");
        assert_eq!(v["queries"][0], v["queries"][1], "the two sides are not one plan\n  {a}\n  {b}");
    }
    // An element type that holds every value of the column's.
    let ddl = "CREATE TABLE t (a smallint, b varchar(10));";
    let v = bound(ddl, ROWS, "INSERT INTO t (a, b) SELECT * FROM unnest($1::bigint[], $2::text[])");
    assert_eq!(v["queries"][0], v["queries"][1]);
}

#[test]
fn the_unnest_side_may_be_any_query_over_the_call() {
    let same = |b: &str| {
        let v = bound(T, ROWS, b);
        assert_eq!(v["binding"], "gather");
        v
    };
    same("INSERT INTO t (a, b) SELECT u.a, u.b FROM unnest($1::integer[], $2::text[]) AS u (a, b)");
    same("INSERT INTO t (b, a) SELECT u.b, u.a FROM unnest($1::integer[], $2::text[]) AS u (a, b)");
    same("INSERT INTO t (a, b) WITH u AS (SELECT * FROM unnest($1::integer[], $2::text[]) AS x (a, b)) SELECT a, b FROM u");
    // One that stores other rows is lowered too, to two plans: that they differ is a prover's to
    // find, and the frontend's to hand it.
    let v = same("INSERT INTO t (a, b) SELECT u.a, u.b FROM unnest($1::integer[], $2::text[]) AS u (a, b) WHERE u.a > 0");
    assert_ne!(v["queries"][0], v["queries"][1]);
    // One array with no alias is the column `unnest` of the rows `unnest`, as Postgres names it.
    let ddl = "CREATE TABLE t (a integer);";
    let rows = "INSERT INTO t (a) VALUES ($1), ($2)";
    for b in [
        "INSERT INTO t (a) SELECT unnest FROM unnest($1::integer[])",
        "INSERT INTO t (a) SELECT u FROM unnest($1::integer[]) AS u",
        "INSERT INTO t (a) SELECT u.x FROM unnest($1::integer[]) AS u (x)",
    ] {
        assert_eq!(bound(ddl, rows, b)["binding"], "gather", "{b}");
    }
}

#[test]
fn a_cell_that_is_not_a_parameter_or_null_is_not_bound() {
    let ddl = "CREATE TABLE t (id serial PRIMARY KEY, a integer, b text, at timestamptz DEFAULT now());";
    for (rows, star) in [
        // Generated: Lean's `proved-gather-generated`.
        (
            "INSERT INTO t (id, a, b) VALUES (DEFAULT, $1, $2), (DEFAULT, $3, $4)",
            "INSERT INTO t (a, b) SELECT * FROM unnest($1::integer[], $2::text[])",
        ),
        (
            "INSERT INTO t (a, b, at) VALUES ($1, $2, now()), ($3, $4, now())",
            "INSERT INTO t (a, b, at) SELECT * FROM unnest($1::integer[], $2::text[], $3::timestamptz[])",
        ),
        // Computed: Lean's `proved-gather-computed`.
        ("INSERT INTO t (a, b) VALUES ($1 + 1, $2), ($3 + 1, $4)", "INSERT INTO t (a, b) SELECT * FROM unnest($1::integer[], $2::text[])"),
        ("INSERT INTO t (a, b) VALUES ($1, 'x'), ($2, 'x')", "INSERT INTO t (a, b) SELECT * FROM unnest($1::integer[], $2::text[])"),
    ] {
        let m = refusal(ddl, rows, star, true);
        assert!(m.contains("under the gather rule, "), "{m}");
        assert!(lower_refuses(&m), "{m}");
    }
}

/// Whether a refusal under the rule is one of the rule's own conditions on the cells or the width.
fn lower_refuses(m: &str) -> bool {
    ["a VALUES cell that is not a parameter", "cells wide", "arrays for the"].iter().any(|w| m.contains(w))
}

#[test]
fn the_rules_conditions_on_types_are_kept() {
    // An element type that does not hold every value of the column's, in either direction but the
    // widening one.
    unbound("CREATE TABLE t (a bigint, b text);", ROWS, STAR, "not the type of column a");
    unbound(T, ROWS, "INSERT INTO t (a, b) SELECT * FROM unnest($1::text[], $2::text[])", "not the type of column a");
    // A modifier on a cast truncates where an assignment raises.
    unbound(
        "CREATE TABLE t (a integer, b varchar(3));",
        ROWS,
        "INSERT INTO t (a, b) SELECT * FROM unnest($1::integer[], $2::varchar(3)[])",
        "an explicit cast with a modifier truncates",
    );
    unbound(T, "INSERT INTO t (a, b) VALUES ($1::bigint, $2), ($3, $4)", STAR, "not the type of column a");
    // `unnest` flattens an array of arrays, and returns a row's fields as columns.
    unbound(
        "CREATE TABLE t (a integer, b text[]);",
        ROWS,
        "INSERT INTO t (a, b) SELECT * FROM unnest($1::integer[], $2::text[][])",
        "column b has an array type",
    );
    for ddl in [
        "CREATE TYPE pair AS (x integer, y integer); CREATE TABLE t (a integer, b pair);",
        // A row type under a name Postgres predefines a type under, through its schema (#549).
        "CREATE TABLE public.point (x integer, y integer); CREATE TABLE t (a integer, b public.point);",
    ] {
        let ty = if ddl.contains("pair") { "pair" } else { "public.point" };
        let star = format!("INSERT INTO t (a, b) SELECT * FROM unnest($1::integer[], $2::{ty}[])");
        unbound(ddl, ROWS, &star, "column b has a row type");
    }
}

#[test]
fn the_rules_conditions_on_placement_are_kept() {
    // A parameter in two columns, a number no cell uses, and arguments out of order.
    unbound(T, "INSERT INTO t (a, b) VALUES ($1, $2), ($4, $3)", STAR, "is not pinned to one column");
    unbound(T, "INSERT INTO t (a, b) VALUES ($1, $2), ($5, $6)", STAR, "is never used");
    unbound(T, ROWS, "INSERT INTO t (a, b) SELECT * FROM unnest($2::integer[], $1::text[])", "not $1..$k in order");
    // A parameter anywhere else: the two sides number it differently.
    let ddl = "CREATE TABLE t (a integer PRIMARY KEY, b text);";
    unbound(
        ddl,
        "INSERT INTO t (a, b) VALUES ($1, $2), ($3, $4) ON CONFLICT (a) DO UPDATE SET b = $5",
        "INSERT INTO t (a, b) SELECT * FROM unnest($1::integer[], $2::text[]) ON CONFLICT (a) DO UPDATE SET b = $3",
        "a parameter outside the unnest arguments",
    );
    // A row of another width, and a call with another number of arrays.
    unbound(T, "INSERT INTO t (a, b) VALUES ($1, $2), ($3)", STAR, "not 2 cells wide");
    unbound(T, ROWS, "INSERT INTO t (a, b) SELECT * FROM unnest($1::integer[])", "arrays for the 2 columns");
}

#[test]
fn a_values_side_without_a_column_list_writes_the_tables_first_columns() {
    // As Postgres reads it, and as the reduction of the bound pair does: the table's columns in
    // the order the DDL declares them, as many as a row has.
    let ddl = "CREATE TABLE t (a integer, b text, c boolean);";
    let bare = "INSERT INTO t VALUES ($1, $2), ($3, $4)";
    let listed = bound(ddl, ROWS, STAR);
    for other in [STAR, "INSERT INTO t SELECT * FROM unnest($1::integer[], $2::text[])"] {
        let v = bound(ddl, bare, other);
        assert_eq!(v["binding"], "gather");
        assert_eq!(v["queries"], listed["queries"], "{other}");
    }
    // Each array is held to the type of the column its cells are stored in, whatever its name.
    unbound(
        "CREATE TABLE t (b text, a integer);",
        bare,
        "INSERT INTO t SELECT * FROM unnest($1::integer[], $2::text[])",
        "$1 is INTEGER[], not the type of column b",
    );
    // A row wider than the table is no statement.
    unbound(
        T,
        "INSERT INTO t VALUES ($1, $2, $3), ($4, $5, $6)",
        "INSERT INTO t SELECT * FROM unnest($1::integer[], $2::text[], $3::text[])",
        "3 cells wide, for the 2 columns of t",
    );
    // The list the other side writes is its own: the rows go where that side puts them.
    let v = bound("CREATE TABLE t (a integer, b integer);", "INSERT INTO t VALUES ($1, $2)", "INSERT INTO t (b, a) SELECT * FROM unnest($1::integer[], $2::integer[])");
    assert_eq!(v["binding"], "gather");
    assert_ne!(v["queries"][0], v["queries"][1], "two orders of the columns are one plan");
}

#[test]
fn the_call_is_one_unnest_in_a_from_as_it_stands() {
    unbound(
        T,
        ROWS,
        "INSERT INTO t (a, b) SELECT x.a, y.b FROM unnest($1::integer[]) AS x (a), unnest($2::text[]) AS y (b)",
        "calls unnest in a FROM 2 times",
    );
    unbound(T, ROWS, "INSERT INTO t (a, b) SELECT unnest($1::integer[]), unnest($2::text[])", "calls unnest in a FROM 0 times");
    unbound(
        T,
        ROWS,
        "INSERT INTO t (a, b) SELECT u.a, u.b FROM unnest($1::integer[], $2::text[]) WITH ORDINALITY AS u (a, b, n)",
        "WITH ORDINALITY",
    );
    // An argument that is not a parameter as it stands: an array built of parameters has them
    // outside the arguments, and one built of one is still no parameter.
    let built = "INSERT INTO t (a, b) SELECT * FROM unnest(ARRAY[$1, $2]::integer[], $3::text[])";
    unbound(T, ROWS, built, "a parameter outside the unnest arguments");
    let built = "INSERT INTO t (a, b) SELECT * FROM unnest(ARRAY[$1]::integer[], $2::text[])";
    unbound(T, ROWS, built, "not a parameter cast to an array type");
    unbound(T, ROWS, "INSERT INTO t (a, b) SELECT * FROM unnest($1, $2::text[])", "not a parameter cast to an array type");
}

#[test]
fn the_declared_catalog_reads_no_parameter_under_the_rule_either() {
    let _asked = gathering();
    match lower_with(&pair(T, ROWS, STAR), CatalogSource::Declared) {
        Err(FrontendError::ParameterMisaligned(m)) => {
            assert!(m.starts_with("shape:") && m.contains("under the gather rule, "), "{m}")
        }
        other => panic!("expected the shape's refusal, got {other:?}"),
    }
}

#[test]
fn another_dialect_is_never_lowered_under_the_rule() {
    // The rule is stated of Postgres. The other dialects read the declared catalog alone.
    let _asked = gathering();
    let question = "INSERT INTO t (a, b) SELECT * FROM unnest(?, ?)";
    for (dialect, rows, star) in [
        (Dialect::MySql, "INSERT INTO t (a, b) VALUES (?, ?), (?, ?)", question),
        (Dialect::Sqlite, "INSERT INTO t (a, b) VALUES (?1, ?2), (?3, ?4)", "INSERT INTO t (a, b) SELECT * FROM unnest(?1, ?2)"),
        (Dialect::MySql, ROWS, STAR),
        (Dialect::Sqlite, ROWS, STAR),
    ] {
        match lower_with_dialect(&pair(T, rows, star), CatalogSource::Declared, dialect) {
            Ok(v) => panic!("{dialect:?}: lowered to {v}"),
            Err(e) => assert!(!e.to_string().contains("gather rule"), "{dialect:?}: {e}"),
        }
    }
}

#[test]
fn a_reader_of_a_plan_reads_its_binding_or_refuses_the_plan() {
    use sqleq::ir::{self, Binding, TranslateError};
    let v = bound(T, ROWS, STAR);
    assert_eq!(ir::binding(&v), Ok(Binding::Gather));
    assert!(ir::Input::parse(&v).is_ok());
    let plain = bound(T, "SELECT a FROM t WHERE a > $1", "SELECT a FROM t WHERE $1 < a");
    assert_eq!(ir::binding(&plain), Ok(Binding::Index));
    // A name this build has never heard of, and a field that is no name at all: not `$N` bound
    // alike, which is what a reader that skipped the field would take the plan for.
    for (other, named) in [(serde_json::json!("solved"), "solved"), (serde_json::json!(7), "7"), (Value::Null, "null")] {
        let mut plan = v.clone();
        plan["binding"] = other;
        assert_eq!(ir::binding(&plan), Err(TranslateError::UnknownBinding(named.into())));
        assert!(matches!(ir::Input::parse(&plan), Err(TranslateError::UnknownBinding(_))), "{named}");
    }
}
