// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! An inferred parameter is never narrower than the type Postgres gives it (issue #122).
//!
//! Postgres types an untyped `$N` at its first use, from the operand it meets: in
//! `n + 0 = $1 AND $1 > 0 AND $1 < 1`, over a `numeric` `n`, `$1` is a `numeric`, and on
//! `t = {(1, 0.5)}` with `$1 = '0.5'` the query returns a row. Type inference ranked the literal's
//! integer above an operand it reads no type from, so `$1` was an integer and QED proved the query
//! equivalent to `false`. A lowered query in which an inferred integer parameter meets a `numeric` or
//! float value is now refused (`src/param_types.rs`).
//!
//! The same order decides what a cast over a parameter does. In `n = $1 AND $1::int = 0`, `$1` is a
//! `numeric` and `$1::int` rounds it; the frontend dropped every unqualified cast over a parameter
//! as its type, which made that query one plan with `n = $1 AND $1 = 0`. A cast to a type other than
//! the one inference gave the parameter is now refused (`src/casts.rs`, rule 1).
//!
//! These pin the lowering and run no prover; the pairs under `tests/pairs/params/` run them.

use serde_json::Value;
use sqleq::{lower_with, CatalogSource, FrontendError};

const T: &str = r#"create table "t" ("id" INTEGER, "a" INTEGER, "n" NUMERIC, "f" DOUBLE PRECISION);"#;

fn pair(q0: &str, q1: &str) -> String {
    format!("{T}\n{q0};\n{q1};")
}

fn refused_in(src: CatalogSource, q0: &str, q1: &str) {
    match lower_with(&pair(q0, q1), src) {
        Err(FrontendError::Unsupported(m)) => assert!(
            m.contains("inferred as an integer"),
            "{src:?}: refused for {m:?}\n{q0}\n{q1}"
        ),
        Err(e) => panic!("{src:?}: expected a refusal, got {e}\n{q0}\n{q1}"),
        Ok(_) => panic!("{src:?}: expected a refusal, but it lowered\n{q0}\n{q1}"),
    }
}

fn lowers_in(src: CatalogSource, q0: &str, q1: &str) {
    if let Err(e) = lower_with(&pair(q0, q1), src) {
        panic!("{src:?}: expected Ok, got {e}\n{q0}\n{q1}");
    }
}

/// `q0` and the same query with `$1 < 1` written `$1 <= 0`, a rewrite right for integers only.
fn rewritten(q: &str) -> (String, String) {
    (format!("{q} AND $1 < 1"), format!("{q} AND $1 <= 0"))
}

#[test]
fn an_integer_parameter_next_to_a_numeric_is_refused() {
    let seeded = CatalogSource::InferredSeeded;
    refused_in(
        seeded,
        r#"SELECT "id" FROM "t" WHERE "n" + 0 = $1 AND $1 > 0 AND $1 < 1"#,
        r#"SELECT "id" FROM "t" WHERE false"#,
    );
    for q in [
        r#"SELECT "id" FROM "t" WHERE "n" * 2 = $1"#,
        r#"SELECT "id" FROM "t" GROUP BY "id" HAVING avg("a") = $1"#,
        r#"SELECT "id" FROM "t" WHERE $1 IN (SELECT "n" * 2 FROM "t")"#,
        r#"SELECT "id" FROM "t" WHERE abs("n") = $1"#,
        r#"SELECT "id" FROM "t" WHERE coalesce("n", 0) = $1"#,
        r#"SELECT "id" FROM "t" WHERE (SELECT max("n") FROM "t") = $1"#,
        // Arithmetic types the parameter too, and so does a division by a `numeric` literal.
        r#"SELECT "id" FROM "t" WHERE "n" + $1 > 0"#,
        r#"SELECT "id" FROM "t" WHERE $1 / 2.0 > "n""#,
        r#"SELECT "id" FROM "t" WHERE greatest("n", $1) > 0"#,
        // A float: `double precision` arithmetic.
        r#"SELECT "id" FROM "t" WHERE "f" * 2 = $1"#,
    ] {
        let (q0, q1) = rewritten(q);
        refused_in(seeded, &q0, &q1);
    }
    refused_in(
        seeded,
        r#"SELECT "id" FROM "t" WHERE "n" - 0 = $1 AND $1 BETWEEN 0 AND 1"#,
        r#"SELECT "id" FROM "t" WHERE "n" - 0 = $1 AND ($1 = 0 OR $1 = 1)"#,
    );
    refused_in(
        seeded,
        r#"SELECT "n" + 0 = $1, $1 < 1 FROM "t""#,
        r#"SELECT "n" + 0 = $1, $1 <= 0 FROM "t""#,
    );
    // Two queries that lower to one plan are not exempt: the order Postgres types `$1` in is the
    // statement's, `numeric` here and integer if `$1 < 1` came first.
    let q = r#"SELECT "id" FROM "t" WHERE "n" * 2 = $1 AND $1 < 1"#;
    refused_in(seeded, q, r#"SELECT "id" FROM "t" WHERE $1 < 1 AND "n" * 2 = $1"#);
    // Under the inferring catalog, which types the columns from their use too.
    let (q0, q1) = rewritten(r#"SELECT "id" FROM "t" GROUP BY "id" HAVING avg("a") = $1"#);
    refused_in(CatalogSource::Inferred, &q0, &q1);
}

#[test]
fn a_parameter_postgres_types_as_an_integer_still_lowers() {
    for src in [CatalogSource::InferredSeeded, CatalogSource::Inferred] {
        for q in [
            // `$1 + 0` types `$1` before the comparison does: an integer.
            r#"SELECT "id" FROM "t" WHERE "n" = $1 + 0"#,
            // An integer column.
            r#"SELECT "id" FROM "t" WHERE "a" = $1"#,
        ] {
            let (q0, q1) = rewritten(q);
            lowers_in(src, &q0, &q1);
        }
    }
    let seeded = CatalogSource::InferredSeeded;
    // A bare `numeric` column: inference unifies `$1` with it, a `numeric` too.
    let (q0, q1) = rewritten(r#"SELECT "id" FROM "t" WHERE "n" = $1"#);
    lowers_in(seeded, &q0, &q1);
    // An argument whose type the function fixes, and a count.
    lowers_in(
        seeded,
        r#"SELECT "id" FROM "t" WHERE round("n", $1) > 0"#,
        r#"SELECT "id" FROM "t" WHERE round("n", $1) > 1"#,
    );
    lowers_in(
        seeded,
        r#"SELECT "id" FROM "t" WHERE "a" = $1 LIMIT $2"#,
        r#"SELECT "id" FROM "t" WHERE "a" = $1 ORDER BY "id" LIMIT $2"#,
    );
    // A parameter cast wherever it appears is typed by its cast, whichever use comes first.
    let (q0, q1) = (
        r#"SELECT "id" FROM "t" WHERE "n" * 2 = $1::int AND $1::int < 1"#,
        r#"SELECT "id" FROM "t" WHERE "n" * 2 = $1::int AND $1::int <= 0"#,
    );
    lowers_in(seeded, q0, q1);
    // One bare use is enough for the order to matter again. The cast rule sees it first: the bare
    // `$1` meets arithmetic, which states no type, so `$1::int` is no cast every use states.
    let (q0, q1) = (
        r#"SELECT "id" FROM "t" WHERE "n" * 2 = $1 AND $1::int < 1"#,
        r#"SELECT "id" FROM "t" WHERE "n" * 2 = $1 AND $1::int <= 0"#,
    );
    match lower_with(&pair(q0, q1), seeded) {
        Err(FrontendError::Unsupported(m)) => {
            assert!(m.contains("not every use of $1 states that type"), "refused for {m:?}")
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn a_declared_parameter_type_is_the_client_s() {
    // A client that declares the parameter an integer gets an integer comparison, as Postgres gives it.
    let sql = format!(
        "{T}\ndeclare function QP1(INTEGER) returns INTEGER;\n\
         SELECT \"id\" FROM \"t\" WHERE \"n\" * 2 = $1 AND $1 < 1;\n\
         SELECT \"id\" FROM \"t\" WHERE \"n\" * 2 = $1 AND $1 <= 0;"
    );
    if let Err(e) = lower_with(&sql, CatalogSource::InferredSeeded) {
        panic!("expected Ok, got {e}");
    }
}

/// A cast to the type its operand already has is the identity, so `$2::uuid::uuid` and `$2::uuid`
/// are one plan. The inner cast is the parameter's own type and dropped; the outer one used to be
/// read through `q_exact_varbinary`, which split the plans.
#[test]
fn a_repeated_cast_over_a_parameter_lowers_to_one_plan() {
    let ddl = r#"create table "t" ("id" UUID PRIMARY KEY, "a" INTEGER);"#;
    let one = r#"UPDATE "t" SET "a" = $1 WHERE "id" = $2::uuid"#;
    for other in [
        r#"UPDATE "t" SET "a" = $1 WHERE "id" = $2::uuid::UUID"#,
        r#"UPDATE "t" SET "a" = $1 WHERE "id" = ($2::uuid)::uuid"#,
        r#"UPDATE "t" SET "a" = $1 WHERE "id" = CAST($2::uuid AS uuid)"#,
    ] {
        let v: Value = lower_with(&format!("{ddl}\n{other};\n{one};"), CatalogSource::InferredSeeded)
            .unwrap_or_else(|e| panic!("expected Ok, got {e}\n{other}"));
        assert_eq!(v["queries"][0], v["queries"][1], "{other}");
    }
}

#[test]
fn a_cast_over_a_parameter_to_another_type_is_refused() {
    let q0 = r#"SELECT "id" FROM "t" WHERE "n" = $1 AND $1::int = 0"#;
    let q1 = r#"SELECT "id" FROM "t" WHERE "n" = $1 AND $1 = 0"#;
    // Under the seeded catalog: the inferring one types `n` from its use, an integer here, which
    // makes the cast the parameter's own type there.
    match lower_with(&pair(q0, q1), CatalogSource::InferredSeeded) {
        Err(FrontendError::Unsupported(m)) => {
            assert!(m.contains("is cast to INT but inferred as numeric"), "refused for {m:?}")
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
    // A cast to the parameter's own type is its type and nothing more, and still dropped.
    for (q0, q1) in [
        (r#"SELECT "id" FROM "t" WHERE "a" = $1::bigint"#, r#"SELECT "id" FROM "t" WHERE "a" = $1"#),
        (
            r#"SELECT "id" FROM "t" WHERE "n" > $1::numeric"#,
            r#"SELECT "id" FROM "t" WHERE "n" >= $1::numeric"#,
        ),
        (
            r#"SELECT "id" FROM "t" WHERE "a" = $1 LIMIT $2::int"#,
            r#"SELECT "id" FROM "t" WHERE "a" = $1 LIMIT $2"#,
        ),
        // An array cast states its element's type, the one inference gives an array parameter.
        (
            r#"SELECT "id" FROM "t" WHERE "a" = ANY($1::bigint[])"#,
            r#"SELECT "id" FROM "t" WHERE "a" = ANY($1::integer[])"#,
        ),
    ] {
        lowers_in(CatalogSource::InferredSeeded, q0, q1);
    }
}

/// The type the lowered pair gives `QP1`.
fn qp1_type(q: &str) -> String {
    fn find(v: &Value) -> Option<String> {
        match v {
            Value::Object(m) if m.get("operator").and_then(Value::as_str) == Some("QP1") => {
                m.get("type").and_then(Value::as_str).map(str::to_string)
            }
            Value::Object(m) => m.values().find_map(find),
            Value::Array(a) => a.iter().find_map(find),
            _ => None,
        }
    }
    let v = lower_with(&pair(q, q), CatalogSource::InferredSeeded)
        .unwrap_or_else(|e| panic!("expected Ok, got {e}\n{q}"));
    find(&v["queries"][0]).unwrap_or_else(|| panic!("no QP1 in {q}"))
}

#[test]
fn a_parameter_in_arithmetic_takes_its_partners_type() {
    // Postgres gives `$1` the type of the operand it meets: a `numeric` column's, a literal's.
    assert_eq!(qp1_type(r#"SELECT "id" FROM "t" WHERE "n" + $1 > 0"#), "REAL");
    assert_eq!(qp1_type(r#"SELECT "id" FROM "t" WHERE "a" + $1 > 0"#), "INTEGER");
    assert_eq!(qp1_type(r#"SELECT "id" FROM "t" WHERE $1 + 1 > "a""#), "INTEGER");
    // Next to an operand inference cannot type, no guess: an integer here would be narrower than
    // the `numeric` Postgres gives it.
    assert_eq!(qp1_type(r#"SELECT sum("n") / $1 FROM "t""#), "VARBINARY");
}

/// `IS [NOT] DISTINCT FROM` is a comparison, which Postgres resolves through `=` (issue #566). A
/// parameter under it takes its partner's type, and an integer one that meets a `numeric` or a
/// float there is refused, as under `=`. It was typed by its other uses alone: in
/// `n IS DISTINCT FROM $1 AND $1 > 0 AND $1 < 1` an integer, and both provers proved the query
/// equivalent to `false`, which `t = {(1, 1)}` and `$1 = 0.5` tell apart.
#[test]
fn a_parameter_under_is_distinct_from_takes_its_partners_type() {
    for (q, ty) in [
        (r#"SELECT "id" FROM "t" WHERE "n" IS DISTINCT FROM $1 AND $1 > 0 AND $1 < 1"#, "REAL"),
        (r#"SELECT "id" FROM "t" WHERE $1 IS NOT DISTINCT FROM "n" AND $1 > 0 AND $1 < 1"#, "REAL"),
        (r#"SELECT "id" FROM "t" WHERE "a" IS DISTINCT FROM $1"#, "INTEGER"),
        (r#"SELECT "id" FROM "t" WHERE $1 IS DISTINCT FROM 1.5"#, "REAL"),
        // In a subquery too.
        (
            r#"SELECT "id" FROM "t" WHERE EXISTS (SELECT 1 FROM "t" AS "u" WHERE "u"."n" IS DISTINCT FROM $1) AND $1 > 0"#,
            "REAL",
        ),
    ] {
        assert_eq!(qp1_type(q), ty, "{q}");
    }
    // Whatever the partner, the type is the one `=` gives the parameter beside it: a float
    // column's, which the IR keeps opaque, included.
    for partner in [r#""n""#, r#""a""#, r#""f""#, "1.5", "1", "'x'", r#""n"::int"#] {
        for op in ["IS DISTINCT FROM", "IS NOT DISTINCT FROM"] {
            let distinct = format!(r#"SELECT "id" FROM "t" WHERE {partner} {op} $1"#);
            let equal = format!(r#"SELECT "id" FROM "t" WHERE {partner} = $1"#);
            assert_eq!(qp1_type(&distinct), qp1_type(&equal), "{distinct}");
        }
    }
    // Next to an operand inference reads no type from, the parameter is typed by its other uses,
    // an integer here, and the pair is refused as it is under `=`.
    let seeded = CatalogSource::InferredSeeded;
    for op in ["IS DISTINCT FROM", "IS NOT DISTINCT FROM"] {
        refused_in(
            seeded,
            &format!(r#"SELECT "id" FROM "t" WHERE "n" + 0 {op} $1 AND $1 > 0 AND $1 < 1"#),
            r#"SELECT "id" FROM "t" WHERE false"#,
        );
        let (q0, q1) = rewritten(&format!(r#"SELECT "id" FROM "t" WHERE "f" * 2 {op} $1"#));
        refused_in(seeded, &q0, &q1);
        let (q0, q1) = rewritten(&format!(r#"SELECT "id" FROM "t" WHERE coalesce("n", 0) {op} $1"#));
        refused_in(seeded, &q0, &q1);
    }
    // An integer partner leaves the integer right, in both catalogs.
    for src in [seeded, CatalogSource::Inferred] {
        let (q0, q1) = rewritten(r#"SELECT "id" FROM "t" WHERE "a" IS DISTINCT FROM $1"#);
        lowers_in(src, &q0, &q1);
    }
    // Only a parameter is typed by it: two columns the DDL types apart lower as they did, where
    // under `=` their union is a type conflict.
    let q = r#"SELECT "id" FROM "t" WHERE "a" IS DISTINCT FROM "n""#;
    lowers_in(seeded, q, q);
}

/// Two rows are compared field by field, so a parameter that is a field takes its partner's type,
/// as it does in the comparisons written out. It took none: in a pair that names `$1` in row
/// comparisons only, it was a value of no known type, and `NOT ((a, id) > ($1, $2))` against
/// `(a, id) <= ($1, $2)` went unproved.
#[test]
fn a_parameter_that_is_a_field_of_a_row_takes_its_partners_type() {
    for (row, written) in [
        (r#"("a", "n") > ($1, $2)"#, r#""a" > $1 OR ("a" = $1 AND "n" > $2)"#),
        (r#"("a", "n") <= ($1, $2)"#, r#""a" < $1 OR ("a" = $1 AND "n" <= $2)"#),
        (r#"("a", "n") = ($1, $2)"#, r#""a" = $1 AND "n" = $2"#),
        (r#"($1, $2) <> ("a", "n")"#, r#"NOT ($1 = "a" AND $2 = "n")"#),
        (r#"("a", "n") IS DISTINCT FROM ($1, $2)"#, r#""a" IS DISTINCT FROM $1 OR "n" IS DISTINCT FROM $2"#),
        (r#"ROW("a", "n") IS NOT DISTINCT FROM ROW($1, $2)"#, r#""a" IS NOT DISTINCT FROM $1 AND "n" IS NOT DISTINCT FROM $2"#),
        (r#"("a", "n") >= ($1, 1.5)"#, r#""a" > $1 OR ("a" = $1 AND "n" >= 1.5)"#),
    ] {
        let (row, written) =
            (format!(r#"SELECT "id" FROM "t" WHERE {row}"#), format!(r#"SELECT "id" FROM "t" WHERE {written}"#));
        for k in [1, 2] {
            if row.contains(&format!("${k}")) {
                assert_eq!(param_type(&row, k), param_type(&written, k), "${k} in {row}");
            }
        }
    }
    assert_eq!(param_type(r#"SELECT "id" FROM "t" WHERE ("a", "n") > ($1, $2)"#, 1), "INTEGER");
    assert_eq!(param_type(r#"SELECT "id" FROM "t" WHERE ("a", "n") > ($1, $2)"#, 2), "REAL");
    // An integer field next to a `numeric` one is refused as the scalar is (#122, #566).
    let seeded = CatalogSource::InferredSeeded;
    for cmp in ["<", "=", "IS DISTINCT FROM"] {
        refused_in(
            seeded,
            &format!(r#"SELECT "id" FROM "t" WHERE ("n" + 0, "id") {cmp} ($1, 1) AND $1 > 0 AND $1 < 1"#),
            r#"SELECT "id" FROM "t" WHERE false"#,
        );
    }
    // Two columns that are a pair of fields are typed by nothing new: a `numeric` against an
    // integer column lowers, where the scalar `=` is a type conflict.
    let q = r#"SELECT "id" FROM "t" WHERE ("a", "id") = ("n", "id")"#;
    lowers_in(seeded, q, q);
}

/// The type the plan gives `$k`, by its `QPk` node.
fn param_type(q: &str, k: u32) -> String {
    fn find(v: &Value, name: &str) -> Option<String> {
        match v {
            Value::Object(m) if m.get("operator").and_then(Value::as_str) == Some(name) => {
                m.get("type").and_then(Value::as_str).map(str::to_string)
            }
            Value::Object(m) => m.values().find_map(|x| find(x, name)),
            Value::Array(a) => a.iter().find_map(|x| find(x, name)),
            _ => None,
        }
    }
    let ddl = r#"create table "t" ("id" INTEGER, "a" INTEGER, "n" NUMERIC, "s" TEXT, "p" BOOLEAN);"#;
    let v = lower_with(&format!("{ddl}\n{q};\n{q};"), CatalogSource::InferredSeeded)
        .unwrap_or_else(|e| panic!("expected Ok, got {e}\n{q}"));
    find(&v["queries"][0], &format!("QP{k}")).unwrap_or_else(|| panic!("no QP{k} in {q}"))
}

#[test]
fn a_parameter_among_coalesce_arguments_takes_the_others_type() {
    // Postgres resolves the arguments of COALESCE, NULLIF, GREATEST and LEAST to one type, so a
    // parameter there takes the others' (#174). It was opaque, and `NOT` over the opaque COALESCE
    // reached the QED prover ill-sorted.
    assert_eq!(param_type(r#"SELECT NOT COALESCE("s" = $1, $2) AS "x" FROM "t""#, 2), "BOOLEAN");
    assert_eq!(param_type(r#"SELECT COALESCE("p", $1) FROM "t""#, 1), "BOOLEAN");
    assert_eq!(param_type(r#"SELECT COALESCE("a", $1) FROM "t""#, 1), "INTEGER");
    assert_eq!(param_type(r#"SELECT COALESCE("s", $1) FROM "t""#, 1), "VARCHAR");
    assert_eq!(param_type(r#"SELECT NULLIF("a", $1) FROM "t""#, 1), "INTEGER");
    assert_eq!(param_type(r#"SELECT GREATEST("a", 1.5, $1) FROM "t""#, 1), "REAL");
    // Evidence that does not agree says nothing.
    assert_eq!(param_type(r#"SELECT COALESCE("s", "a", $1) FROM "t""#, 1), "VARBINARY");
    // A parameter something else typed keeps that type.
    assert_eq!(param_type(r#"SELECT COALESCE("a", $1) FROM "t" WHERE $1 = "n""#, 1), "REAL");
    // Two columns of two numeric types are not unified: `COALESCE(a, n)` still lowers.
    lowers_in(CatalogSource::InferredSeeded, r#"SELECT COALESCE("a", "n") FROM "t""#, r#"SELECT COALESCE("a", "n") FROM "t""#);
}

/// The refusal's message for `q` against itself under the seeded catalog and `ddl`.
fn nullif_refusal(ddl: &str, q: &str) -> String {
    match lower_with(&format!("{ddl}\n{q};\n{q};"), CatalogSource::InferredSeeded) {
        Err(FrontendError::Unsupported(m)) => m,
        Err(e) => panic!("expected a refusal, got {e}\n{q}"),
        Ok(v) => panic!("expected a refusal, but it lowered to {v}\n{q}"),
    }
}

#[test]
fn an_untyped_parameter_as_nullifs_second_argument_takes_the_firsts_type() {
    // Inference reads no type off an aggregate or an expression, so `$1` beside `SUM(a)` reaches the
    // lowering untyped. Postgres types it as NULLIF's first argument (`PREPARE` says `bigint` for the
    // first of these), and so does the lowering; it was refused as a VARBINARY against a REAL (#251).
    assert_eq!(param_type(r#"SELECT "id", NULLIF(SUM("a"), $1) FROM "t" GROUP BY "id""#, 1), "REAL");
    assert_eq!(param_type(r#"SELECT "id", NULLIF(COUNT(*), $1) FROM "t" GROUP BY "id""#, 1), "INTEGER");
    assert_eq!(param_type(r#"SELECT NULLIF("a" + 1, $1) FROM "t""#, 1), "INTEGER");
    assert_eq!(param_type(r#"SELECT NULLIF(SUM("n"), $1) FROM "t""#, 1), "REAL");
    // It is the parameter that takes the type: there is no cast of it.
    let ddl = r#"create table "t" ("id" INTEGER, "a" INTEGER, "n" NUMERIC, "s" TEXT, "p" BOOLEAN);"#;
    let q = r#"SELECT "id", NULLIF(SUM("a"), $1) FROM "t" GROUP BY "id""#;
    let v = lower_with(&format!("{ddl}\n{q};\n{q};"), CatalogSource::InferredSeeded).unwrap();
    assert!(!v.to_string().contains(r#""operator":"CAST""#), "{v}");

    // A parameter with a type of its own is a typed value, and is checked as one: over an INTEGER,
    // `$1::numeric` compares at numeric, and cast to INTEGER 1.5 would be 2.
    let m = nullif_refusal(ddl, r#"SELECT NULLIF("a", $1::numeric) FROM "t""#);
    assert!(m.contains("NULLIF of a value of type INTEGER against one of type REAL"), "{m}");
    // So is one a client declared, of an opaque type included.
    let declared = format!("{ddl}\ndeclare function QP1(INTEGER) returns DOUBLE PRECISION;");
    let m = nullif_refusal(&declared, r#"SELECT "id", NULLIF(SUM("a"), $1) FROM "t" GROUP BY "id""#);
    assert!(m.contains("NULLIF of a value of type REAL against one of type VARBINARY"), "{m}");
}

#[test]
fn inputs_that_are_all_of_unknown_type_are_text() {
    // Postgres resolves the results of a CASE, and the arguments of COALESCE and its kin, to one
    // type, and to `text` when every one is of unknown type: `CASE WHEN p THEN $1 ELSE $2 END`
    // prepares with both parameters `text`. They were left opaque, and a set operation pairing such
    // a CASE with a text column was refused (#214).
    for k in [1, 2] {
        assert_eq!(param_type(r#"SELECT CASE WHEN "p" THEN $1 ELSE $2 END FROM "t""#, k), "VARCHAR");
        assert_eq!(param_type(r#"SELECT COALESCE($1, $2) FROM "t""#, k), "VARCHAR");
        assert_eq!(param_type(r#"SELECT GREATEST($1, $2) FROM "t""#, k), "VARCHAR");
        assert_eq!(param_type(r#"SELECT NULLIF($1, $2) FROM "t""#, k), "VARCHAR");
    }
    // A NULL is of unknown type too, written or implied by a missing ELSE.
    assert_eq!(param_type(r#"SELECT CASE WHEN "p" THEN $1 ELSE NULL END FROM "t""#, 1), "VARCHAR");
    assert_eq!(param_type(r#"SELECT CASE WHEN "p" THEN $1 END FROM "t""#, 1), "VARCHAR");
    assert_eq!(param_type(r#"SELECT COALESCE($1, NULL) FROM "t""#, 1), "VARCHAR");

    // One input with a type decides, as before.
    assert_eq!(param_type(r#"SELECT CASE WHEN "p" THEN $1 ELSE 0 END FROM "t""#, 1), "INTEGER");
    assert_eq!(param_type(r#"SELECT CASE WHEN "p" THEN $1 ELSE "n" END FROM "t""#, 1), "REAL");
    // So does another use of the parameter, anywhere in the pair: the default is taken last.
    for k in [1, 2] {
        assert_eq!(param_type(r#"SELECT CASE WHEN "p" THEN $1 ELSE $2 END FROM "t" WHERE "a" = $2"#, k), "INTEGER");
    }
    assert_eq!(param_type(r#"SELECT COALESCE($1, $2) FROM "t" WHERE "a" = $2"#, 2), "INTEGER");
    // A parameter under a cast is not of unknown type, and types the rest.
    assert_eq!(param_type(r#"SELECT CASE WHEN "p" THEN $1 ELSE $2::integer END FROM "t""#, 1), "INTEGER");

    // Two parameters that are only compared are of unknown type to this pass, and stay so: nothing
    // makes `$1 = $2` a comparison of strings. (Opaque is the wider reading.)
    assert_eq!(param_type(r#"SELECT "id" FROM "t" WHERE $1 = $2"#, 1), "VARBINARY");
    // The condition's parameters are not the results'.
    assert_eq!(param_type(r#"SELECT CASE WHEN $1 = $2 THEN $3 ELSE $4 END FROM "t""#, 1), "VARBINARY");
    assert_eq!(param_type(r#"SELECT CASE WHEN $1 = $2 THEN $3 ELSE $4 END FROM "t""#, 3), "VARCHAR");
}

#[test]
fn a_column_nobody_declared_is_not_typed_text_by_a_case_beside_it() {
    // In the catalog that infers its columns, `x` has no type, and it is in `$1`'s class. Resolving
    // that class as text would type a column of a table nobody declared, so it is left alone.
    let q = r#"SELECT CASE WHEN true THEN $1 ELSE $2 END FROM "u" WHERE "x" = $1"#;
    let v = lower_with(&format!("{q};\n{q};"), CatalogSource::Inferred).unwrap_or_else(|e| panic!("expected Ok, got {e}"));
    let text = v.to_string();
    assert!(!text.contains(r#""operator":"QP1","type":"VARCHAR""#) && !text.contains(r#""type":"VARCHAR","operator":"QP1""#), "{v}");
    assert!(!v["schemas"].to_string().contains("VARCHAR"), "{v}");
}

/// A table with columns of types inference has no class for, for the tests of #285.
const U: &str = r#"create table "t" ("id" INTEGER PRIMARY KEY, "a" BIGINT, "u" UUID, "f" DOUBLE PRECISION, "j" JSONB, "tags" TEXT[], "ts" TIMESTAMP, "s" TEXT);"#;

fn lowered(src: CatalogSource, q0: &str, q1: &str) -> Result<Value, FrontendError> {
    lower_with(&format!("{U}\n{q0};\n{q1};"), src)
}

/// A cast over a parameter is the identity only where Postgres gave the parameter that type. For a
/// type inference has no class for, the cast is dropped where every use of the parameter states the
/// type: a cast to it, a comparison with a column the DDL declares of it, a value stored in one.
#[test]
fn a_cast_to_the_type_every_use_states_is_one_plan_with_the_bare_parameter() {
    for (q0, q1) in [
        (r#"SELECT "id" FROM "t" WHERE "u" = $1::uuid"#, r#"SELECT "id" FROM "t" WHERE "u" = $1"#),
        (r#"SELECT "id" FROM "t" WHERE "u" IN ($1::uuid, $2::uuid)"#, r#"SELECT "id" FROM "t" WHERE "u" IN ($1, $2)"#),
        (r#"SELECT "id" FROM "t" WHERE "a" = ANY($1::bigint[])"#, r#"SELECT "id" FROM "t" WHERE "a" = ANY($1)"#),
        (r#"SELECT "id" FROM "t" WHERE "u" = ANY($1::uuid[])"#, r#"SELECT "id" FROM "t" WHERE "u" = ANY($1)"#),
        (r#"SELECT "id" FROM "t" WHERE "tags" = $1::text[]"#, r#"SELECT "id" FROM "t" WHERE "tags" = $1"#),
        (r#"SELECT "id" FROM "t" WHERE "f" = $1::float8"#, r#"SELECT "id" FROM "t" WHERE "f" = $1"#),
        (r#"SELECT "id" FROM "t" WHERE "f" BETWEEN $1::double precision AND $2"#, r#"SELECT "id" FROM "t" WHERE "f" BETWEEN $1 AND $2"#),
        (r#"UPDATE "t" SET "j" = $1::jsonb WHERE "id" = $2"#, r#"UPDATE "t" SET "j" = $1 WHERE "id" = $2"#),
        (r#"INSERT INTO "t" ("id", "u") VALUES ($1, $2::uuid)"#, r#"INSERT INTO "t" ("id", "u") VALUES ($1, $2)"#),
    ] {
        let v = lowered(CatalogSource::InferredSeeded, q0, q1).unwrap_or_else(|e| panic!("expected Ok, got {e}\n{q0}\n{q1}"));
        assert_eq!(v["queries"][0], v["queries"][1], "{q0}\n{q1}");
    }
}

#[test]
fn a_cast_to_a_type_some_use_does_not_state_is_refused() {
    for (q0, q1) in [
        // #285's three pairs: an array is not its element.
        (r#"SELECT "id" FROM "t" WHERE "a" = ($1)::bigint[]"#, r#"SELECT "id" FROM "t" WHERE "a" = ($1)::bigint"#),
        (r#"SELECT "id", ($1)::bigint[] AS "x" FROM "t""#, r#"SELECT "id", ($1)::bigint AS "x" FROM "t""#),
        (r#"SELECT ($1)::bigint[] AS "s" UNION ALL SELECT "s" FROM "t""#, r#"SELECT $1 AS "s" UNION ALL SELECT "s" FROM "t""#),
        // The column is another type than the cast's: `float4` rounds what a `double precision`
        // parameter holds, and a `date` drops what a `timestamp` one holds.
        (r#"SELECT "id" FROM "t" WHERE "f" = $1::float4"#, r#"SELECT "id" FROM "t" WHERE "f" = $1"#),
        (r#"SELECT "id" FROM "t" WHERE "ts" = ANY($1::date[])"#, r#"SELECT "id" FROM "t" WHERE "ts" = ANY($1)"#),
        (r#"SELECT "id" FROM "t" WHERE "j" = $1::json"#, r#"SELECT "id" FROM "t" WHERE "j" = $1::jsonb"#),
        // A use that states no type.
        (r#"SELECT "id", ($1)::jsonb AS "x" FROM "t""#, r#"SELECT "id", $1 AS "x" FROM "t""#),
        (r#"SELECT "id" FROM "t" WHERE "u" = $1::uuid"#, r#"SELECT "id" FROM "t" WHERE "u" = $1 OR lower($1) = 'x'"#),
        // One query, two casts, in two orders.
        (
            r#"SELECT "id" FROM "t" WHERE "a" = ANY($1::int[]) AND "s" = ANY($1::text[])"#,
            r#"SELECT "id" FROM "t" WHERE "s" = ANY($1::text[]) AND "a" = ANY($1::int[])"#,
        ),
    ] {
        match lowered(CatalogSource::InferredSeeded, q0, q1) {
            Err(FrontendError::Unsupported(m)) => {
                assert!(m.contains("not every use of $1 states that type"), "refused for {m:?}\n{q0}\n{q1}")
            }
            other => panic!("expected a refusal, got {other:?}\n{q0}\n{q1}"),
        }
    }
}

/// A pair that numbers its parameters differently is refused for that, as before: there two uses of
/// `$1` are two parameters, and that they state two types is the misalignment's doing.
#[test]
fn a_misaligned_pair_is_still_refused_as_misaligned() {
    for (q0, q1) in [
        (
            r#"SELECT "id" FROM "t" WHERE "u" = $1::uuid AND "j" = $2::jsonb"#,
            r#"SELECT "id" FROM "t" WHERE "j" = $1::jsonb AND "u" = $2::uuid"#,
        ),
        (
            r#"SELECT "id" FROM "t" WHERE "u" = $1::uuid AND "f" = $2"#,
            r#"SELECT "id" FROM "t" WHERE "f" = $1 AND "u" = $2::uuid"#,
        ),
    ] {
        match lowered(CatalogSource::InferredSeeded, q0, q1) {
            Err(FrontendError::ParameterMisaligned(_)) => {}
            other => panic!("expected a misalignment, got {other:?}\n{q0}\n{q1}"),
        }
    }
}

/// Temporal columns, for the tests of #299.
const TEMPORAL: &str = r#"create table "t" ("id" INTEGER PRIMARY KEY, "ts" TIMESTAMP, "tz" TIMESTAMPTZ, "d" DATE, "s" TEXT);"#;

/// A cast over a parameter is a conversion wherever some other use makes the parameter another
/// type, a type inference has a class for included: it keeps the temporal classes apart in a
/// comparison, so its own test did not see these.
#[test]
fn a_temporal_cast_beside_a_column_of_another_temporal_type_is_refused() {
    for (q0, q1) in [
        // A `date` drops what a `timestamp` parameter holds.
        (r#"SELECT "id" FROM "t" WHERE "ts" = $1::date"#, r#"SELECT "id" FROM "t" WHERE "ts" = $1"#),
        // A `timestamptz` reads an offset that a `timestamp` drops.
        (r#"SELECT "id" FROM "t" WHERE "ts" = $1::timestamptz"#, r#"SELECT "id" FROM "t" WHERE "ts" = $1"#),
        (r#"SELECT "id" FROM "t" WHERE "d" = $1::timestamp"#, r#"SELECT "id" FROM "t" WHERE "d" = $1"#),
        (r#"SELECT "id" FROM "t" WHERE "ts" BETWEEN $1::date AND $2"#, r#"SELECT "id" FROM "t" WHERE "ts" BETWEEN $1 AND $2"#),
        // A bare select item is a `text`.
        (r#"SELECT "id", $1::timestamptz AS "at" FROM "t""#, r#"SELECT "id", $1 AS "at" FROM "t""#),
        (r#"SELECT "id", ($1)::bigint AS "x" FROM "t""#, r#"SELECT "id", $1 AS "x" FROM "t""#),
    ] {
        match lower_with(&format!("{TEMPORAL}\n{q0};\n{q1};"), CatalogSource::InferredSeeded) {
            Err(FrontendError::Unsupported(m)) => {
                assert!(m.contains("not every use of $1 states that type"), "refused for {m:?}\n{q0}\n{q1}")
            }
            other => panic!("expected a refusal, got {other:?}\n{q0}\n{q1}"),
        }
    }
}

const V: &str = r#"create type public.mood as enum ('sad', 'ok');
create table "w" ("x" INTEGER, "y" REAL);
create table "t" ("id" INTEGER PRIMARY KEY, "b" BIT(3), "b5" BIT(5), "b1" BIT, "vb" BIT VARYING, "z" TIME WITH TIME ZONE, "m" public.mood, "r" REAL, "r2" REAL, "f" DOUBLE PRECISION, "u" UUID, "v" UUID, "tags" VARCHAR(3) ARRAY);"#;

fn lowered_over(ddl: &str, q0: &str, q1: &str) -> Result<Value, FrontendError> {
    lower_with(&format!("{ddl}\n{q0};\n{q1};"), CatalogSource::InferredSeeded)
}

/// A typmod computes something whatever the type: `$1::bit(3)` truncates as `$1::varchar(3)` does.
/// For a type inference has no class for, only an array was asked about its element's typmod, so
/// the cast was dropped and the pair was one plan (#298's review). An unquoted `bit` with no length
/// is `bit(1)`. The type a use states has no typmod, so a `bit(5)` column and `$1::bit(3)` agree on
/// what the parameter is, and the cast is kept, not refused.
#[test]
fn a_typmod_on_a_type_with_no_class_keeps_the_cast() {
    for (q0, q1) in [
        (r#"SELECT "id" FROM "t" WHERE "b" = $1::bit(3)"#, r#"SELECT "id" FROM "t" WHERE "b" = $1"#),
        (r#"SELECT "id" FROM "t" WHERE "b5" = $1::bit(3)"#, r#"SELECT "id" FROM "t" WHERE "b5" = $1"#),
        (r#"SELECT "id" FROM "t" WHERE "b1" = $1::bit"#, r#"SELECT "id" FROM "t" WHERE "b1" = $1"#),
        (r#"SELECT "id" FROM "t" WHERE "vb" = $1::varbit(5)"#, r#"SELECT "id" FROM "t" WHERE "vb" = $1"#),
        (r#"SELECT "id" FROM "t" WHERE "z" = $1::timetz(0)"#, r#"SELECT "id" FROM "t" WHERE "z" = $1"#),
        (r#"SELECT "id" FROM "t" WHERE "tags" = $1::varchar(3) ARRAY"#, r#"SELECT "id" FROM "t" WHERE "tags" = $1"#),
    ] {
        let v = lowered_over(V, q0, q1).unwrap_or_else(|e| panic!("expected Ok, got {e}\n{q0}\n{q1}"));
        assert_ne!(v["queries"][0], v["queries"][1], "{q0}\n{q1}");
    }
}

/// Pairs #298 refused that Postgres runs as one statement (its review): `$1 IS NULL` types
/// nothing, and a type is the same type under each name Postgres reads as it.
#[test]
fn a_null_test_and_another_spelling_of_the_type_leave_the_cast_dropped() {
    for (q0, q1) in [
        (r#"SELECT "id" FROM "t" WHERE ("u" = $1::uuid OR $1 IS NULL)"#, r#"SELECT "id" FROM "t" WHERE ("u" = $1 OR $1 IS NULL)"#),
        (r#"SELECT "id" FROM "t" WHERE "z" = $1::timetz"#, r#"SELECT "id" FROM "t" WHERE "z" = $1"#),
        (r#"SELECT "id" FROM "t" WHERE "vb" = $1::varbit"#, r#"SELECT "id" FROM "t" WHERE "vb" = $1"#),
        (r#"SELECT "id" FROM "t" WHERE "m" = $1::mood"#, r#"SELECT "id" FROM "t" WHERE "m" = $1"#),
        (r#"SELECT "id" FROM "t" WHERE "u" = $1::pg_catalog.uuid"#, r#"SELECT "id" FROM "t" WHERE "u" = $1"#),
        // An `IN` list no item can widen: its parameters are the column's type.
        (r#"SELECT "id" FROM "t" WHERE "u" IN ($1, $2) AND "v" = $1::uuid"#, r#"SELECT "id" FROM "t" WHERE "u" IN ($1, $2) AND "v" = $1"#),
        (r#"SELECT "id" FROM "t" WHERE "u" IN ($1, $2::uuid, NULL) AND "v" = $1::uuid"#, r#"SELECT "id" FROM "t" WHERE "u" IN ($1, $2::uuid, NULL) AND "v" = $1"#),
        (r#"SELECT "id" FROM "t" WHERE "u" IN ($1, "v") AND "v" = $1::uuid"#, r#"SELECT "id" FROM "t" WHERE "u" IN ($1, "v") AND "v" = $1"#),
        // A value stored where the statement writes each output out.
        (r#"INSERT INTO "t" ("id", "r", "f") SELECT "w"."x", "w"."y", $1::float8 FROM "w""#, r#"INSERT INTO "t" ("id", "r", "f") SELECT "w"."x", "w"."y", $1 FROM "w""#),
    ] {
        let v = lowered_over(V, q0, q1).unwrap_or_else(|e| panic!("expected Ok, got {e}\n{q0}\n{q1}"));
        assert_eq!(v["queries"][0], v["queries"][1], "{q0}\n{q1}");
    }
}

/// Uses that were read as stating the column's type and do not (#298's and #302's reviews). Each
/// pair was one plan, and Postgres tells its two sides apart.
#[test]
fn a_use_the_column_does_not_type_states_nothing() {
    for (q0, q1) in [
        // An `IN` list resolves one common type over the column and its items, and a typed item
        // widens it: `$1` is a `double precision`.
        (r#"SELECT "id" FROM "t" WHERE "r" IN ($1, $2::float8) AND "r2" = $1::real"#, r#"SELECT "id" FROM "t" WHERE "r" IN ($1, $2::float8) AND "r2" = $1"#),
        // So does a parameter another use typed first.
        (r#"SELECT "id" FROM "t" WHERE "f" = $2 AND "r" IN ($1, $2) AND "r2" = $1::real"#, r#"SELECT "id" FROM "t" WHERE "f" = $2 AND "r" IN ($1, $2) AND "r2" = $1"#),
        // A column of another type among the items.
        (r#"SELECT "id" FROM "t" WHERE "r" IN ($1, "f") AND "r2" = $1::real"#, r#"SELECT "id" FROM "t" WHERE "r" IN ($1, "f") AND "r2" = $1"#),
        // `"w".*` is two outputs, so the value after it is stored in `f`, not in `r`.
        (r#"INSERT INTO "t" ("id", "r", "f") SELECT "w".*, $1::float4 FROM "w""#, r#"INSERT INTO "t" ("id", "r", "f") SELECT "w".*, $1 FROM "w""#),
        // The other branch of a set operation types the parameter, a `real`, before the column
        // it is stored in does.
        (r#"INSERT INTO "t" ("id", "f") SELECT 1, $1::float8 UNION ALL SELECT "x", "y" FROM "w""#, r#"INSERT INTO "t" ("id", "f") SELECT 1, $1 UNION ALL SELECT "x", "y" FROM "w""#),
        // A name that is not the column's type's: another schema's, and the other float.
        (r#"SELECT "id" FROM "t" WHERE "m" = $1::app.mood"#, r#"SELECT "id" FROM "t" WHERE "m" = $1"#),
        (r#"SELECT "id" FROM "t" WHERE "r" = $1::float(25)"#, r#"SELECT "id" FROM "t" WHERE "r" = $1"#),
    ] {
        match lowered_over(V, q0, q1) {
            Err(FrontendError::Unsupported(m)) => {
                assert!(m.contains("not every use of $1 states that type"), "refused for {m:?}\n{q0}\n{q1}")
            }
            other => panic!("expected a refusal, got {other:?}\n{q0}\n{q1}"),
        }
    }
}

#[test]
fn a_temporal_cast_to_the_type_its_other_uses_state_is_still_one_plan() {
    for (q0, q1) in [
        (r#"SELECT "id" FROM "t" WHERE "ts" = $1::timestamp"#, r#"SELECT "id" FROM "t" WHERE "ts" = $1"#),
        (r#"SELECT "id" FROM "t" WHERE "tz" = $1::timestamptz"#, r#"SELECT "id" FROM "t" WHERE "tz" = $1"#),
        (r#"SELECT "id" FROM "t" WHERE "d" = $1::date"#, r#"SELECT "id" FROM "t" WHERE "d" = $1"#),
        // Compared with a cast, the parameter has the cast's type.
        (r#"SELECT "id" FROM "t" WHERE "ts"::date = $1::date"#, r#"SELECT "id" FROM "t" WHERE "ts"::date = $1"#),
        (r#"SELECT "id", $1::text AS "x" FROM "t""#, r#"SELECT "id", $1 AS "x" FROM "t""#),
        // A branch of a set operation is typed by the other branch, not as a select item.
        (r#"SELECT $1::text AS "s" UNION ALL SELECT "s" FROM "t""#, r#"SELECT $1 AS "s" UNION ALL SELECT "s" FROM "t""#),
        (r#"UPDATE "t" SET "ts" = $1::timestamp WHERE "id" = $2"#, r#"UPDATE "t" SET "ts" = $1 WHERE "id" = $2"#),
    ] {
        let v = lower_with(&format!("{TEMPORAL}\n{q0};\n{q1};"), CatalogSource::InferredSeeded)
            .unwrap_or_else(|e| panic!("expected Ok, got {e}\n{q0}\n{q1}"));
        assert_eq!(v["queries"][0], v["queries"][1], "{q0}\n{q1}");
    }
}

/// The tables of #302's review.
const W: &str = r#"create table "u" ("x" INTEGER, "y" DATE);
create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "b" INTEGER, "s" TEXT, "d" DATE, "d2" DATE, "ts" TIMESTAMP, "lo" TIMESTAMP, "hi" TIMESTAMP);"#;

/// A cast over a parameter is dropped only where every use of the parameter is one that is read
/// and states the cast's type, whatever the type (#302's review). A use that is not read used to
/// leave the decision to inference where it has a class for the type, and inference reads no type
/// off these. Each pair was one plan, and Postgres tells its two sides apart.
#[test]
fn a_cast_beside_a_use_that_is_not_read_is_refused() {
    for (q0, q1) in [
        // (a) A column of a derived table.
        (
            r#"SELECT "q"."id" FROM (SELECT "id", "ts" FROM "t") AS "q" WHERE "q"."ts" = $1::date"#,
            r#"SELECT "q"."id" FROM (SELECT "id", "ts" FROM "t") AS "q" WHERE "q"."ts" = $1"#,
        ),
        // (b) The subject of a `BETWEEN` over timestamps: a `timestamp`, which `$1::date` truncates.
        (
            r#"SELECT "id" FROM "t" WHERE $1 BETWEEN "lo" AND "hi" AND "d" = $1::date"#,
            r#"SELECT "id" FROM "t" WHERE $1 BETWEEN "lo" AND "hi" AND "d" = $1"#,
        ),
        // (c) Compared with a string, a `text`: `'1'` is not `'01'`, though `1` is `01`.
        (
            r#"SELECT "id" FROM "t" WHERE $1 = '01' AND "a" = $1::int"#,
            r#"SELECT "id" FROM "t" WHERE $1 = '1' AND "a" = $1::int"#,
        ),
        // (d) An argument of a function: `abs` makes it a `double precision`.
        (
            r#"SELECT "id" FROM "t" WHERE abs($1) < 1 AND "a" = $1::int"#,
            r#"SELECT "id" FROM "t" WHERE abs($1) < 1 AND "a" = $1"#,
        ),
        // (e), (f) An `IN` list another item widens, to a `timestamp` and to a `numeric`.
        (
            r#"SELECT "id" FROM "t" WHERE "d" IN ($1, $2::timestamp) AND "d2" = $1::date"#,
            r#"SELECT "id" FROM "t" WHERE "d" IN ($1, $2::timestamp) AND "d2" = $1"#,
        ),
        (
            r#"SELECT "id" FROM "t" WHERE "a" NOT IN ($1, 2.5) AND "b" = $1::int"#,
            r#"SELECT "id" FROM "t" WHERE "a" NOT IN ($1, 2.5) AND "b" = $1"#,
        ),
        // (g) A value stored after a wildcard.
        (
            r#"INSERT INTO "t" ("id", "d", "ts") SELECT "u".*, $1::date FROM "u""#,
            r#"INSERT INTO "t" ("id", "d", "ts") SELECT "u".*, $1 FROM "u""#,
        ),
        // An operand of arithmetic, an argument of `coalesce`, a branch of a longer set operation,
        // and an item after a wildcard in a branch.
        (
            r#"SELECT "id" FROM "t" WHERE "a" + $1 > 0 AND "b" = $1::int"#,
            r#"SELECT "id" FROM "t" WHERE "a" + $1 > 0 AND "b" = $1"#,
        ),
        (
            r#"SELECT "id" FROM "t" WHERE coalesce($1, "a") > 0 AND "b" = $1::int"#,
            r#"SELECT "id" FROM "t" WHERE coalesce($1, "a") > 0 AND "b" = $1"#,
        ),
        (
            r#"SELECT $1::int AS "x" UNION ALL SELECT "a" FROM "t" UNION ALL SELECT "b" FROM "t""#,
            r#"SELECT $1 AS "x" UNION ALL SELECT "a" FROM "t" UNION ALL SELECT "b" FROM "t""#,
        ),
        (
            r#"SELECT "u".*, $1::int FROM "u" UNION ALL SELECT "u".*, "x" FROM "u""#,
            r#"SELECT "u".*, $1 FROM "u" UNION ALL SELECT "u".*, "x" FROM "u""#,
        ),
        // Read, and another type than the cast's: a pattern is a `text`, and a subquery's bare
        // item a `text` whatever it is compared with.
        (
            r#"SELECT "id" FROM "t" WHERE "s" LIKE $1 AND "a" = $1::int"#,
            r#"SELECT "id" FROM "t" WHERE "s" LIKE $1 AND "a" = $1"#,
        ),
        (
            r#"SELECT "id" FROM "t" WHERE "a" IN (SELECT $1::bigint)"#,
            r#"SELECT "id" FROM "t" WHERE "a" IN (SELECT $1)"#,
        ),
        // The argument of `date`, which Postgres makes a `timestamptz`.
        (
            r#"SELECT "id" FROM "t" WHERE date("ts") = date($1) AND "d" = $1::date"#,
            r#"SELECT "id" FROM "t" WHERE date("ts") = date($1) AND "d" = $1"#,
        ),
    ] {
        match lower_with(&format!("{W}\n{q0};\n{q1};"), CatalogSource::InferredSeeded) {
            Err(FrontendError::Unsupported(m)) => {
                assert!(m.contains("not every use of $1 states that type"), "refused for {m:?}\n{q0}\n{q1}")
            }
            other => panic!("expected a refusal, got {other:?}\n{q0}\n{q1}"),
        }
    }
}

/// The uses that are read, each beside a cast to the type it states: the pair stays one plan.
#[test]
fn a_cast_beside_uses_that_are_read_and_state_its_type_is_one_plan() {
    for (q0, q1) in [
        // A count is a `bigint`.
        (
            r#"SELECT "id" FROM "t" WHERE "a" = $1 ORDER BY "id" LIMIT $2::bigint OFFSET $3::int"#,
            r#"SELECT "id" FROM "t" WHERE "a" = $1 ORDER BY "id" LIMIT $2 OFFSET $3"#,
        ),
        // A pattern is a `text`.
        (r#"SELECT "id" FROM "t" WHERE "s" LIKE $1::text"#, r#"SELECT "id" FROM "t" WHERE "s" LIKE $1"#),
        (r#"SELECT "id" FROM "t" WHERE "s" NOT ILIKE $1::varchar"#, r#"SELECT "id" FROM "t" WHERE "s" NOT ILIKE $1"#),
        // A constant: a number is its own type, a string makes the comparison one of `text`.
        (r#"SELECT "id" FROM "t" WHERE $1::int = 5 AND "id" = $1"#, r#"SELECT "id" FROM "t" WHERE $1 = 5 AND "id" = $1"#),
        (r#"SELECT "id" FROM "t" WHERE $1::text = 'x' AND "s" = $1"#, r#"SELECT "id" FROM "t" WHERE $1 = 'x' AND "s" = $1"#),
        // The subject of a `BETWEEN` and of an `IN` list.
        (
            r#"SELECT "id" FROM "t" WHERE $1::timestamp BETWEEN "lo" AND "hi" AND "ts" = $1"#,
            r#"SELECT "id" FROM "t" WHERE $1 BETWEEN "lo" AND "hi" AND "ts" = $1"#,
        ),
        (r#"SELECT "id" FROM "t" WHERE $1::int IN ("a", "b")"#, r#"SELECT "id" FROM "t" WHERE $1 IN ("a", "b")"#),
        (r#"SELECT "id" FROM "t" WHERE $1::date NOT IN ("d", "d2")"#, r#"SELECT "id" FROM "t" WHERE $1 NOT IN ("d", "d2")"#),
        // An item of a select list is a `text`, in a subquery too; in a set operation of two
        // branches it is what the other branch's item is.
        (r#"SELECT "id" FROM "t" WHERE "s" IN (SELECT $1::text)"#, r#"SELECT "id" FROM "t" WHERE "s" IN (SELECT $1)"#),
        (r#"SELECT $1::int AS "x" UNION ALL SELECT "a" FROM "t""#, r#"SELECT $1 AS "x" UNION ALL SELECT "a" FROM "t""#),
        (r#"SELECT "d" FROM "t" UNION SELECT $1::date"#, r#"SELECT "d" FROM "t" UNION SELECT $1"#),
        // Two parameters compared with each other are `text`, and one type between them.
        (
            r#"SELECT "id" FROM "t" WHERE "s" = $1::text AND $1 = $2"#,
            r#"SELECT "id" FROM "t" WHERE "s" = $1 AND $1 = $2"#,
        ),
        // Two rows are compared field by field.
        (
            r#"SELECT "id" FROM "t" WHERE ("d", "a") = ($1::date, $2::int)"#,
            r#"SELECT "id" FROM "t" WHERE ("d", "a") = ($1, $2)"#,
        ),
        // `date(x)` is a `date`.
        (r#"SELECT "id" FROM "t" WHERE date("ts") = $1::date"#, r#"SELECT "id" FROM "t" WHERE date("ts") = $1"#),
        // `IS NULL` types nothing.
        (
            r#"SELECT "id" FROM "t" WHERE ("d" = $1::date OR $1 IS NULL)"#,
            r#"SELECT "id" FROM "t" WHERE ("d" = $1 OR $1 IS NULL)"#,
        ),
    ] {
        let v = lower_with(&format!("{W}\n{q0};\n{q1};"), CatalogSource::InferredSeeded)
            .unwrap_or_else(|e| panic!("expected Ok, got {e}\n{q0}\n{q1}"));
        assert_eq!(v["queries"][0], v["queries"][1], "{q0}\n{q1}");
    }
}

const NUMBERS: &str = r#"create table "t" ("id" BIGINT PRIMARY KEY, "a" INTEGER, "b" INTEGER, "n" NUMERIC, "f" DOUBLE PRECISION, "g" DOUBLE PRECISION, "s" TEXT);
create table "u" ("k" INTEGER PRIMARY KEY, "n" NUMERIC);"#;

fn seeded(q0: &str, q1: &str) -> Result<Value, FrontendError> {
    lower_with(&format!("{NUMBERS}\n{q0};\n{q1};"), CatalogSource::InferredSeeded)
}

/// Each pair is refused with a message that holds `needle`.
fn each_refused(needle: &str, pairs: &[(&str, &str)]) {
    for (q0, q1) in pairs {
        match seeded(q0, q1) {
            Err(FrontendError::Unsupported(m)) => assert!(m.contains(needle), "refused for {m:?}\n{q0}\n{q1}"),
            other => panic!("expected a refusal, got {other:?}\n{q0}\n{q1}"),
        }
    }
}

fn each_lowers(pairs: &[(&str, &str)]) {
    for (q0, q1) in pairs {
        if let Err(e) = seeded(q0, q1) {
            panic!("expected Ok, got {e}\n{q0}\n{q1}");
        }
    }
}

/// The plan has one type for a parameter and Postgres one for each statement (issue #583). In
/// `n < $1 AND $1 / 2 > a` the comparison comes first and `$1` is a `numeric`; with the conjuncts
/// the other way round the division does, `$1` is an integer, and `3 / 2` is `1`, not `1.5`. The
/// plan typed `$1` as a `numeric` for both and divided numerics in both, so each of these pairs
/// was proved, and `t = {(1, 1, 1.0)}` with `$1 = 3` tells the two apart.
#[test]
fn a_parameter_typed_by_the_order_of_its_uses_is_not_divided() {
    each_refused(
        "is divided",
        &[
            (
                r#"SELECT "a" FROM "t" WHERE "n" < $1 AND $1 / 2 > "a""#,
                r#"SELECT "a" FROM "t" WHERE $1 / 2 > "a" AND "n" < $1"#,
            ),
            // The select list is read before the `WHERE`, and a derived table before both.
            (
                r#"SELECT "a", $1 / 2 FROM "t" WHERE "n" < $1"#,
                r#"SELECT "a", $1 / 2 FROM (SELECT "a", "n" FROM "t" WHERE "n" < $1) AS "q""#,
            ),
            // An integer through arithmetic, `coalesce` and `abs`, and beside an integer column.
            (
                r#"SELECT "a" FROM "t" WHERE "n" < $1 AND ($1 + 1) / 2 > "a""#,
                r#"SELECT "a" FROM "t" WHERE ($1 + 1) / 2 > "a" AND "n" < $1"#,
            ),
            (
                r#"SELECT "a" FROM "t" WHERE "n" < $1 AND coalesce($1, 0) / 2 > "a""#,
                r#"SELECT "a" FROM "t" WHERE coalesce($1, 0) / 2 > "a" AND "n" < $1"#,
            ),
            (
                r#"SELECT "a" FROM "t" WHERE "n" < $1 AND abs($1 - 1) / "a" > "a""#,
                r#"SELECT "a" FROM "t" WHERE abs($1 - 1) / "a" > "a" AND "n" < $1"#,
            ),
            (
                r#"SELECT "a" FROM "t" WHERE "n" < $1 AND "a" / $1 > 1"#,
                r#"SELECT "a" FROM "t" WHERE "a" / $1 > 1 AND "n" < $1"#,
            ),
        ],
    );
    each_lowers(&[
        // A division by a `numeric` is one whatever `$1` is, and so is no division at all.
        (
            r#"SELECT "a" FROM "t" WHERE "n" < $1 AND $1 / 2.5 > "a""#,
            r#"SELECT "a" FROM "t" WHERE $1 / 2.5 > "a" AND "n" < $1"#,
        ),
        (
            r#"SELECT "a" FROM "t" WHERE "n" < $1 AND $1 * 2 > "a""#,
            r#"SELECT "a" FROM "t" WHERE $1 * 2 > "a" AND "n" < $1"#,
        ),
        (
            r#"SELECT "a" FROM "t" WHERE "n" < $1 AND $1 % 2 > "a""#,
            r#"SELECT "a" FROM "t" WHERE $1 % 2 > "a" AND "n" < $1"#,
        ),
        // Every use says integer: the order types nothing.
        (
            r#"SELECT "a" FROM "t" WHERE "a" < $1 AND $1 / 2 > "b""#,
            r#"SELECT "a" FROM "t" WHERE $1 / 2 > "b" AND "a" < $1"#,
        ),
    ]);
}

/// A cast the query wrote types the parameter beside it: `a::numeric / $1` makes `$1` a `numeric`
/// wherever it comes, and `a / $1` an integer. The plan spells the two alike, a conversion of `a`
/// under the division, and is told which it is by a mark the lowering leaves on the cast until the
/// plan is emitted (`types::WRITTEN`).
#[test]
fn a_cast_the_query_wrote_types_the_parameter_beside_it() {
    each_lowers(&[
        (r#"SELECT "a"::numeric / $1 FROM "t" WHERE "a" > 0"#, r#"SELECT "a"::numeric / $1 FROM "t" WHERE 0 < "a""#),
        (
            r#"SELECT "a"::numeric / $1 FROM "t" WHERE "n" < $1"#,
            r#"SELECT "a"::numeric / $1 FROM "t" WHERE $1 > "n""#,
        ),
        (
            r#"SELECT CAST("a" AS double precision) / $1 FROM "t" WHERE "f" < $1"#,
            r#"SELECT CAST("a" AS double precision) / $1 FROM "t" WHERE $1 > "f""#,
        ),
    ]);
    each_refused(
        "is divided",
        &[
            // `b / $1` is the first use in one statement, and an integer division there.
            (
                r#"SELECT "a" FROM "t" WHERE "a"::numeric < $1 AND "b" / $1 > 1"#,
                r#"SELECT "a" FROM "t" WHERE "b" / $1 > 1 AND "a"::numeric < $1"#,
            ),
        ],
    );
    // The mark is the frontend's: no plan carries it, as a key or in a name spelled from a value
    // (the literal beside `n::double precision` is converted by a function named after that cast).
    for q in [
        r#"SELECT "a"::numeric / $1, "a"::double precision, "s"::numeric FROM "t" WHERE "n"::double precision < 1"#,
        r#"INSERT INTO "u" ("k", "n") SELECT "a", "a"::numeric / 3.0 FROM "t" WHERE "n"::double precision > 1"#,
        r#"UPDATE "t" SET "f" = "a"::double precision WHERE "n"::double precision > $1 RETURNING "a"::numeric"#,
    ] {
        let plan = seeded(q, q).unwrap_or_else(|e| panic!("expected Ok, got {e}\n{q}"));
        assert!(!plan.to_string().contains("written"), "{plan}");
    }
    // Under the declared catalog a cast to a float is the plan's own conversion, where the inferred
    // one makes it a function before the lowering: the mark is on other nodes there.
    for q in [
        r#"SELECT "a"::numeric / 2.0, "a"::double precision FROM "t" WHERE "n"::double precision < 1"#,
        r#"INSERT INTO "u" ("k", "n") SELECT "a", "a"::numeric / 3.0 FROM "t" WHERE "n"::double precision > 1"#,
        r#"UPDATE "t" SET "f" = "a"::double precision WHERE "n"::double precision > 1 RETURNING "a"::numeric"#,
    ] {
        let plan = lower_with(&format!("{NUMBERS}\n{q};\n{q};"), CatalogSource::Declared)
            .unwrap_or_else(|e| panic!("expected Ok, got {e}\n{q}"));
        assert!(!plan.to_string().contains("written"), "{plan}");
    }
    // And `a::numeric / 2.0` is still the term `a / 2.0` is.
    let plan = seeded(r#"SELECT "a"::numeric / 2.0 FROM "t""#, r#"SELECT "a" / 2.0 FROM "t""#).unwrap();
    assert_eq!(plan["queries"][0], plan["queries"][1]);
}

/// A function reads an untyped argument by its candidates, a `double precision` where it has
/// several for numbers, and computes with the type it finds: `sqrt(2)` is `1.4142135623730951` as
/// a `double precision` and `1.414213562373095` as a `numeric`, which `=` tells apart (#583).
#[test]
fn a_function_does_not_read_a_parameter_typed_by_the_order_of_its_uses() {
    each_refused(
        "is an argument of",
        &[
            // `sqrt($1)`, `abs($1)` and `round($1)` make `$1` a `double precision` where they come
            // first, so `a < $1` is not `a <= $1 - 1` there: `2.5` is a value.
            (
                r#"SELECT "a" FROM "t" WHERE sqrt($1) > 0 AND "a" < $1"#,
                r#"SELECT "a" FROM "t" WHERE sqrt($1) > 0 AND "a" <= $1 - 1"#,
            ),
            (
                r#"SELECT "a" FROM "t" WHERE abs($1) > 0 AND "a" < $1"#,
                r#"SELECT "a" FROM "t" WHERE abs($1) > 0 AND "a" <= $1 - 1"#,
            ),
            (
                r#"SELECT "a" FROM "t" WHERE round($1) > 0 AND "a" < $1"#,
                r#"SELECT "a" FROM "t" WHERE round($1) > 0 AND "a" <= $1 - 1"#,
            ),
            // A `numeric` in one statement, a `double precision` in the other.
            (
                r#"SELECT sqrt($1) FROM "t" WHERE "n" < $1"#,
                r#"SELECT sqrt($1) FROM (SELECT "n" FROM "t" WHERE "n" < $1) AS "q""#,
            ),
        ],
    );
    each_refused(
        "is under an argument of SQRT",
        &[(
            r#"SELECT "a" FROM "t" WHERE "n" < $1 AND sqrt($1 + 1) > "a""#,
            r#"SELECT "a" FROM "t" WHERE sqrt($1 + 1) > "a" AND "n" < $1"#,
        )],
    );
    each_lowers(&[
        // `abs` of an integer is `abs` of the equal `numeric`.
        (
            r#"SELECT "a" FROM "t" WHERE "n" < $1 AND abs($1 + 1) > "a""#,
            r#"SELECT "a" FROM "t" WHERE abs($1 + 1) > "a" AND "n" < $1"#,
        ),
        // Postgres has one `left`, and it reads an integer there.
        (
            r#"SELECT left("s", $1) FROM "t" WHERE "a" < $1"#,
            r#"SELECT left("s", $1) FROM "t" WHERE $1 > "a""#,
        ),
    ]);
}

/// A parameter that is a float in one statement and an integer or a `numeric` in the other is
/// read alike by nothing (#583): `0.2 + 0.1` is `0.30000000000000004` as a float and `0.3` as a
/// `numeric`, and a float compares a `numeric` literal as the float nearest to it.
#[test]
fn a_parameter_that_is_a_float_by_the_order_of_its_uses_is_refused() {
    each_refused(
        "meets a float and",
        &[
            (
                r#"SELECT "a" FROM "t" WHERE "f" < $1 AND $1 + 0.1 > "g""#,
                r#"SELECT "a" FROM "t" WHERE $1 + 0.1 > "g" AND "f" < $1"#,
            ),
            (
                r#"SELECT "a" FROM "t" WHERE "f" < $1 AND $1 > 0.1000000000000000001"#,
                r#"SELECT "a" FROM "t" WHERE $1 > 0.1000000000000000001 AND "f" < $1"#,
            ),
            (
                r#"SELECT "a" FROM "t" WHERE "f" < $1 AND $1 / 2 > "a""#,
                r#"SELECT "a" FROM "t" WHERE $1 / 2 > "a" AND "f" < $1"#,
            ),
        ],
    );
    // A float wherever it is used.
    each_lowers(&[(
        r#"SELECT "a" FROM "t" WHERE "f" < $1 AND "g" > $1"#,
        r#"SELECT "a" FROM "t" WHERE "g" > $1 AND "f" < $1"#,
    )]);
}

/// Postgres types a parameter at its first use whether or not anything reads that use (issue
/// #582). A `WITH` binding nothing reads and the `ORDER BY` of a subquery that takes no row slice
/// are analysed first and change no row, so the frontend drops them, and typed the parameter by
/// what was left: in each of these `$1` is a `numeric` to Postgres and was an integer to the plan,
/// to which `a < $1` is `a <= $1 - 1`. `t = {(1, 2)}` and `$1 = 2.5` tell the two apart.
#[test]
fn a_parameter_named_in_a_part_that_is_not_read_is_refused() {
    each_refused(
        "is not read",
        &[
            (
                r#"WITH "c" AS (SELECT "id" FROM "t" WHERE "n" < $1) SELECT "a" FROM "t" WHERE "a" < $1"#,
                r#"WITH "c" AS (SELECT "id" FROM "t" WHERE "n" < $1) SELECT "a" FROM "t" WHERE "a" <= $1 - 1"#,
            ),
            // A binding read only by one nothing reads.
            (
                r#"WITH "c" AS (SELECT "id" FROM "t" WHERE "n" < $1), "d" AS (SELECT "id" FROM "c") SELECT "a" FROM "t" WHERE "a" < $1"#,
                r#"WITH "c" AS (SELECT "id" FROM "t" WHERE "n" < $1), "d" AS (SELECT "id" FROM "c") SELECT "a" FROM "t" WHERE "a" <= $1 - 1"#,
            ),
            (
                r#"SELECT "q"."a" FROM (SELECT "a" FROM "t" ORDER BY "n" < $1) AS "q" WHERE "q"."a" < $1"#,
                r#"SELECT "q"."a" FROM (SELECT "a" FROM "t" ORDER BY "n" < $1) AS "q" WHERE "q"."a" <= $1 - 1"#,
            ),
            (
                r#"SELECT "a" FROM "t" WHERE "a" IN (SELECT "a" FROM "t" ORDER BY "n" < $1) AND "a" < $1"#,
                r#"SELECT "a" FROM "t" WHERE "a" IN (SELECT "a" FROM "t" ORDER BY "n" < $1) AND "a" <= $1 - 1"#,
            ),
            (
                r#"SELECT "a" FROM "t" WHERE EXISTS (SELECT 1 FROM "u" ORDER BY "u"."n" < $1) AND "a" < $1"#,
                r#"SELECT "a" FROM "t" WHERE EXISTS (SELECT 1 FROM "u" ORDER BY "u"."n" < $1) AND "a" <= $1 - 1"#,
            ),
            // One statement with the part and one without: the two were one tree to `reflexive`.
            (
                r#"WITH "c" AS (SELECT "id" FROM "t" WHERE "n" < $1) SELECT $1 / 2 FROM "t""#,
                r#"SELECT $1 / 2 FROM "t""#,
            ),
            (
                r#"WITH "c" AS (SELECT "id" FROM "t" WHERE "n" < $1) UPDATE "t" SET "a" = 1 WHERE "a" < $1"#,
                r#"WITH "c" AS (SELECT "id" FROM "t" WHERE "n" < $1) UPDATE "t" SET "a" = 1 WHERE "a" <= $1 - 1"#,
            ),
        ],
    );
    each_lowers(&[
        // Named nowhere else: whatever its type, nothing reads it.
        (
            r#"WITH "c" AS (SELECT "id" FROM "t" WHERE "n" < $1) SELECT "a" FROM "t" WHERE "a" > 0"#,
            r#"WITH "c" AS (SELECT "id" FROM "t" WHERE "n" < $1) SELECT "a" FROM "t" WHERE 0 < "a""#,
        ),
        // A binding that is read, and an `ORDER BY` a row slice reads.
        (
            r#"WITH "c" AS (SELECT "id" FROM "t" WHERE "a" < $1) SELECT "id" FROM "c" WHERE "id" < $1"#,
            r#"WITH "c" AS (SELECT "id" FROM "t" WHERE "a" < $1) SELECT "id" FROM "c" WHERE $1 > "id""#,
        ),
        (
            r#"SELECT "a" FROM "t" WHERE "a" IN (SELECT "a" FROM "t" ORDER BY "a" < $1 LIMIT 1) AND "a" < $1"#,
            r#"SELECT "a" FROM "t" WHERE "a" IN (SELECT "a" FROM "t" ORDER BY "a" < $1 LIMIT 1) AND $1 > "a""#,
        ),
        // The statement's own `ORDER BY` and `LIMIT` are read last, after every other use.
        (
            r#"SELECT "a" FROM "t" WHERE "a" < $1 ORDER BY "n" < $1"#,
            r#"SELECT "a" FROM "t" WHERE $1 > "a" ORDER BY "n" < $1"#,
        ),
        (r#"SELECT "a" FROM "t" WHERE "a" < $1 LIMIT $1"#, r#"SELECT "a" FROM "t" WHERE $1 > "a" LIMIT $1"#),
    ]);
    // The same holds of the pair `reflexive` settles without a plan.
    let pair = |q0: &str, q1: &str| format!("{NUMBERS}\n{q0};\n{q1};");
    assert!(!sqleq::reflexive(&pair(
        r#"WITH "c" AS (SELECT "id" FROM "t" WHERE "n" < $1) SELECT $1 / 2 FROM "t""#,
        r#"SELECT $1 / 2 FROM "t""#,
    )));
    // One statement twice is typed one way.
    let q = r#"WITH "c" AS (SELECT "id" FROM "t" WHERE "n" < $1) SELECT $1 / 2 FROM "t""#;
    assert!(sqleq::reflexive(&pair(q, q)));
}

/// A `RETURNING` list or an `ON CONFLICT` clause the two statements share is compared as text and
/// never lowered, so nothing typed a parameter by it (#582): in `RETURNING n < $1, $1 / 2` the
/// comparison makes `$1` a `numeric`, unless a use before it made it an integer, and the list then
/// returns `1` where it returned `1.5`. So a parameter of such a part is named nowhere else.
#[test]
fn a_parameter_of_a_shared_part_is_named_nowhere_else() {
    each_refused(
        "the two statements share names $1",
        &[
            (
                r#"UPDATE "t" SET "a" = 1 WHERE "id" > coalesce($1, 0) * 0 RETURNING "n" < $1, $1 / 2"#,
                r#"UPDATE "t" SET "a" = 1 WHERE "id" > 0 RETURNING "n" < $1, $1 / 2"#,
            ),
            (
                r#"DELETE FROM "t" WHERE "id" > coalesce($1, 0) * 0 RETURNING "n" < $1, $1 / 2"#,
                r#"DELETE FROM "t" WHERE "id" > 0 RETURNING "n" < $1, $1 / 2"#,
            ),
            (
                r#"INSERT INTO "u" ("k", "n") SELECT "a" + coalesce($1, 0) * 0, 1 FROM "t" RETURNING "n" < $1, $1 / 2"#,
                r#"INSERT INTO "u" ("k", "n") SELECT "a", 1 FROM "t" RETURNING "n" < $1, $1 / 2"#,
            ),
            (
                r#"INSERT INTO "u" ("k", "n") VALUES (1, 1) ON CONFLICT ("k") DO UPDATE SET "n" = CASE WHEN "u"."n" < $1 THEN $1 / 2 ELSE 0 END"#,
                r#"INSERT INTO "u" ("k", "n") VALUES (1 + coalesce($1, 0) * 0, 1) ON CONFLICT ("k") DO UPDATE SET "n" = CASE WHEN "u"."n" < $1 THEN $1 / 2 ELSE 0 END"#,
            ),
            // Both statements name it before the list, in two orders: one types it as a `numeric`
            // and the other as an integer, and the list divides what it finds.
            (
                r#"UPDATE "t" SET "a" = 1 WHERE "n" < $1 AND $1 > 0 RETURNING $1 / 2"#,
                r#"UPDATE "t" SET "a" = 1 WHERE $1 > 0 AND "n" < $1 RETURNING $1 / 2"#,
            ),
        ],
    );
    each_lowers(&[
        // The list alone names it.
        (
            r#"UPDATE "t" SET "a" = 1 WHERE "id" > 0 RETURNING "n" < $1, $1 / 2"#,
            r#"UPDATE "t" SET "a" = 1 WHERE 0 < "id" RETURNING "n" < $1, $1 / 2"#,
        ),
        (
            r#"INSERT INTO "u" ("k", "n") VALUES (1, 1) ON CONFLICT ("k") DO UPDATE SET "n" = $1"#,
            r#"INSERT INTO "u" ("k", "n") VALUES (1, 1.0) ON CONFLICT ("k") DO UPDATE SET "n" = $1"#,
        ),
        // No list, and two lists, which are lowered and compared as values.
        (
            r#"UPDATE "t" SET "a" = 1 WHERE "a" < $1"#,
            r#"UPDATE "t" SET "a" = 1 WHERE $1 > "a""#,
        ),
        (
            r#"UPDATE "t" SET "a" = 1 WHERE "a" < $1 RETURNING "a" + $1"#,
            r#"UPDATE "t" SET "a" = 1 WHERE $1 > "a" RETURNING $1 + "a""#,
        ),
    ]);
}

/// A `WITH` binding that writes has a `RETURNING` list of its own, and Postgres reads an
/// `UPDATE`'s list before its `SET` (#582). Where the query around the binding does not name it,
/// the list is in no plan, and a parameter it names is typed by it all the same: in the first pair
/// `$1` is a `numeric` to the first statement, which leaves `a = 1` at `$1 = 3`, and an integer to
/// the second, which leaves `a = 0`. Where the query names the binding the list is lowered, and
/// the checks of a plan read it beside every other use.
#[test]
fn a_parameter_of_the_list_of_a_binding_that_writes_is_typed_by_it() {
    each_refused(
        "is not read",
        &[
            // The list types what the `SET` reads after it.
            (
                r#"WITH "w" AS (UPDATE "t" SET "a" = CASE WHEN $1 / 2 = 1 THEN 0 ELSE 1 END WHERE "id" = 1 RETURNING "n" < $1) SELECT count(*) FROM "u""#,
                r#"WITH "w" AS (UPDATE "t" SET "a" = CASE WHEN $1 / 2 = 1 THEN 0 ELSE 1 END WHERE "id" = 1 RETURNING "n") SELECT count(*) FROM "u""#,
            ),
            // And what the query around the binding reads.
            (
                r#"WITH "w" AS (UPDATE "t" SET "a" = 0 WHERE "id" = 1 RETURNING "n" < $1) SELECT "k" FROM "u" WHERE "k" < $1"#,
                r#"WITH "w" AS (UPDATE "t" SET "a" = 0 WHERE "id" = 1 RETURNING "n") SELECT "k" FROM "u" WHERE "k" < $1"#,
            ),
            // A `DELETE` reads its `WHERE` first, in both of these: refused for the same reason,
            // which costs a pair Postgres types alike.
            (
                r#"WITH "w" AS (DELETE FROM "t" WHERE "a" = $1 / 2 RETURNING "n" < $1) SELECT count(*) FROM "u""#,
                r#"WITH "w" AS (DELETE FROM "t" WHERE "a" = $1 / 2 RETURNING "n") SELECT count(*) FROM "u""#,
            ),
        ],
    );
    // The same list, read by the query: the plan holds both uses, an integer's and a `numeric`'s.
    each_refused(
        "inferred as an integer",
        &[(
            r#"WITH "w" AS (UPDATE "t" SET "a" = CASE WHEN $1 / 2 = 1 THEN 0 ELSE 1 END WHERE "id" = 1 RETURNING "n" < $1 AS "x") SELECT "x" FROM "w""#,
            r#"WITH "w" AS (UPDATE "t" SET "a" = CASE WHEN $1 / 2 = 1 THEN 0 ELSE 1 END WHERE "id" = 1 RETURNING "n" < $1 + 0 AS "x") SELECT "x" FROM "w""#,
        )],
    );
    each_lowers(&[
        // A list that names no parameter, read or not.
        (
            r#"WITH "w" AS (UPDATE "t" SET "a" = $1 WHERE "id" = $2 RETURNING "id") SELECT count(*) FROM "u""#,
            r#"WITH "w" AS (UPDATE "t" SET "a" = $1 WHERE $2 = "id" RETURNING "id") SELECT count(*) FROM "u""#,
        ),
        (
            r#"WITH "w" AS (UPDATE "t" SET "a" = $1 WHERE "id" = $2 RETURNING "id", "a") SELECT "w"."a", "u"."n" FROM "w" JOIN "u" ON "u"."k" = "w"."id""#,
            r#"WITH "w" AS (UPDATE "t" SET "a" = $1 WHERE $2 = "id" RETURNING "id", "a") SELECT "w"."a", "u"."n" FROM "u" JOIN "w" ON "u"."k" = "w"."id""#,
        ),
        // A list nothing reads, whose parameter is named nowhere else.
        (
            r#"WITH "w" AS (UPDATE "t" SET "a" = 0 WHERE "id" = 1 RETURNING "n" < $1) SELECT count(*) FROM "u""#,
            r#"WITH "w" AS (UPDATE "t" SET "a" = 0 WHERE 1 = "id" RETURNING "n" < $1) SELECT count(*) FROM "u""#,
        ),
    ]);
}

/// The types of the pairs below: two floats, a date and the two timestamps.
const KINDS: &str = r#"create table "t" ("id" BIGINT PRIMARY KEY, "a" INTEGER, "b" INTEGER, "n" NUMERIC, "f" DOUBLE PRECISION, "g" DOUBLE PRECISION, "r" REAL, "d" DATE, "ts" TIMESTAMP, "tz" TIMESTAMPTZ, "s" TEXT);"#;

fn kinds(q0: &str, q1: &str) -> Result<Value, FrontendError> {
    lower_with(&format!("{KINDS}\n{q0};\n{q1};"), CatalogSource::InferredSeeded)
}

/// `SELECT "id" FROM "t" WHERE` each of the two predicates.
fn where_pair(p0: &str, p1: &str) -> (String, String) {
    let q = |p: &str| format!(r#"SELECT "id" FROM "t" WHERE {p}"#);
    (q(p0), q(p1))
}

/// Two Postgres types can be one type to the plan, or none (issue #584). A `real` and a `double
/// precision` are one opaque class, a parameter is a `date` or a `timestamp` for the whole pair
/// and converted where it meets the other, and a cast to a float is a function of no class under
/// an inferring catalog. Postgres types the parameter as the one it meets first, statement by
/// statement, and converts between the two by itself, so both statements run and read the
/// parameter two ways: each pair here is one predicate with its conjuncts in two orders, was
/// proved, and is told apart by Postgres 17 and 18.
#[test]
fn a_parameter_beside_two_types_postgres_converts_between_is_refused() {
    let two_orders = |x: &str, y: &str| where_pair(&format!("{x} AND {y}"), &format!("{y} AND {x}"));
    for (x, y, one, other) in [
        // `2024-01-02 12:00` is the day as a `date`, and after the day's start as a `timestamp`.
        (r#""d" < $1"#, r#""ts" < $1"#, "a date", "a timestamp"),
        // A `timestamp` drops the offset of `12:00+05`, and a `timestamptz` reads it.
        (r#""ts" < $1"#, r#""tz" < $1"#, "a timestamp", "a timestamp with time zone"),
        (r#""d" < $1"#, r#""tz" < $1"#, "a date", "a timestamp with time zone"),
        // `0.1` as a `real` is above `0.1` as a `double precision`.
        (r#""r" < $1"#, r#""f" < $1"#, "a real", "a double precision"),
        // `r * 2` is a `double precision`: Postgres has no `real * integer`.
        (r#""r" < $1"#, r#""r" * 2 < $1"#, "a real", "a double precision"),
        // Two casts, each a function to an inferring catalog.
        (r#""a"::double precision < $1"#, r#""b"::real < $1"#, "a real", "a double precision"),
        (r#""a"::real < $1"#, r#""f" < $1"#, "a real", "a double precision"),
        // `3 / 2` is `1` where the division comes first and `1.5` where the cast does.
        (r#""a"::double precision < $1"#, r#""b" / $1 > 1"#, "a double precision", "an integer"),
        // A cast to a `date` beside the column it is of.
        (r#""ts"::date = $1"#, r#""ts" < $1"#, "a date", "a timestamp"),
        // An array is of its elements' type.
        (r#""r" = ANY($1)"#, r#""f" = ANY($1)"#, "a real", "a double precision"),
        (r#""d" = ANY($1)"#, r#""ts" = ANY($1)"#, "a date", "a timestamp"),
        // The other operations that give their operands one type.
        (r#""r" IN ($1, $2)"#, r#""f" IN ($1, $2)"#, "a real", "a double precision"),
        (r#""r" BETWEEN $1 AND $2"#, r#""f" < $1"#, "a real", "a double precision"),
        (r#"coalesce("r", $1) < 1"#, r#""f" < $1"#, "a real", "a double precision"),
        (r#"("r", "a") < ($1, $2)"#, r#""f" < $1"#, "a real", "a double precision"),
        (r#""r" < $1"#, r#"EXISTS (SELECT 1 FROM "t" "t2" WHERE "t2"."f" < $1)"#, "a real", "a double precision"),
    ] {
        let (q0, q1) = two_orders(x, y);
        match kinds(&q0, &q1) {
            Err(FrontendError::Unsupported(m)) => {
                assert!(m.contains("$1 meets") && m.contains(one) && m.contains(other), "refused for {m:?}\n{q0}")
            }
            got => panic!("expected a refusal, got {got:?}\n{q0}\n{q1}"),
        }
    }
    // One type wherever it is used.
    for (x, y) in [
        (r#""f" < $1"#, r#""g" < $1"#),
        (r#""a" < $1"#, r#""id" < $1"#),
        // Arithmetic over a `double precision` is one, and so is a cast to one.
        (r#""f" < $1"#, r#""g" * 2 < $1"#),
        (r#""f" = $1"#, r#""a"::float8 = $1"#),
        (r#""r" = $1"#, r#""a"::real = $1"#),
        (r#""r" = $1"#, r#""a"::float(24) = $1"#),
        (r#""a"::numeric(10,2) < $1"#, r#""n" < $1"#),
        // The cast is the `date`, whatever it is of.
        (r#""ts"::date = $1"#, r#""d" = $1"#),
        (r#"date("ts") = $1"#, r#""d" = $1"#),
        // Two types Postgres does not convert between: a statement that types `$1` as the one
        // fails where it meets the other, so the order of the uses is the same in both that run.
        (r#""ts" >= $1"#, r#""ts" < $1 + interval '1 day'"#),
        (r#""d" >= $1"#, r#""d" < $1 + 1"#),
    ] {
        let (q0, q1) = two_orders(x, y);
        if let Err(e) = kinds(&q0, &q1) {
            panic!("expected Ok, got {e}\n{q0}\n{q1}");
        }
    }
    // A parameter the query casts is of the cast's type in both statements, whatever is beside
    // it: `ts >= $1::date` compares the timestamp with a date. Every use states that type, or
    // the cast is refused where it is rewritten.
    let (q0, q1) = where_pair(r#""ts"::date = $1"#, r#""ts" >= $1::date AND "ts" < $1::date + 1"#);
    if let Err(e) = kinds(&q0, &q1) {
        panic!("expected Ok, got {e}\n{q0}\n{q1}");
    }
    let (q0, q1) = where_pair(r#""ts" < $1 AND "d" < $1::date"#, r#""d" < $1::date AND "ts" < $1"#);
    match kinds(&q0, &q1) {
        Err(FrontendError::Unsupported(m)) => assert!(m.contains("not every use of $1 states that type"), "{m}"),
        got => panic!("expected a refusal, got {got:?}"),
    }
    // The mark on a cast to or from a date or a time is the frontend's, as the others are.
    for q in [
        r#"SELECT "ts"::date, "d"::timestamp, "ts"::text FROM "t" WHERE "ts"::date = $1 AND "s"::date < $1"#,
        r#"SELECT "ts"::date FROM "t" GROUP BY "ts"::date"#,
    ] {
        let plan = kinds(q, q).unwrap_or_else(|e| panic!("expected Ok, got {e}\n{q}"));
        assert!(!plan.to_string().contains("written"), "{plan}");
    }
    let q = r#"SELECT "ts"::date, "d"::timestamp, "ts"::text FROM "t" WHERE "ts"::date < "d""#;
    let plan = lower_with(&format!("{KINDS}\n{q};\n{q};"), CatalogSource::Declared)
        .unwrap_or_else(|e| panic!("expected Ok, got {e}\n{q}"));
    assert!(!plan.to_string().contains("written"), "{plan}");
}
