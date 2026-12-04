// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The temporal types: DATE, TIME, TIMESTAMP, TIMESTAMPTZ and INTERVAL are kept apart in the IR,
//! every crossing between two of them is a named conversion, and every operation on one is a named
//! function (see `src/types.rs`).
//!
//! Each "not identical" test below is a pair that is **not** equivalent in Postgres and used to
//! lower to IR that a prover proved equal, most of them to byte-identical IR. Reading dates and
//! timestamps as one integer did it: `d + 1` is the next day, not the next microsecond,
//! `CAST(ts AS DATE)` truncates, and `'infinity'::date + 1` is `infinity`. These tests do not run a
//! prover; they pin the lowering that keeps the two sides apart, and the identical lowering that
//! keeps the equivalent shapes provable.

use serde_json::Value;
use sqleq::{lower_with, CatalogSource, FrontendError};

const T: &str = r#"create table "t" ("id" INTEGER, "ts" TIMESTAMP, "d" DATE, "tz" TIMESTAMPTZ, "s" VARCHAR, "dur" INTERVAL, unique ("id"));"#;

fn lower(q0: &str, q1: &str, src: CatalogSource) -> Value {
    lower_with(&format!("{T}\n{q0};\n{q1};"), src).unwrap_or_else(|e| panic!("expected Ok, got {e}"))
}

/// Whether the pair lowers to byte-identical queries, in the corpus runs' mode.
fn identical(q0: &str, q1: &str) -> bool {
    let v = lower(q0, q1, CatalogSource::InferredSeeded);
    v["queries"][0] == v["queries"][1]
}

fn operators(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            if let Some(Value::String(o)) = m.get("operator") {
                out.push(o.clone());
            }
            m.values().for_each(|x| operators(x, out));
        }
        Value::Array(a) => a.iter().for_each(|x| operators(x, out)),
        _ => {}
    }
}

fn ops_of(q0: &str, q1: &str, src: CatalogSource) -> Vec<String> {
    let mut out = Vec::new();
    operators(&lower(q0, q1, src), &mut out);
    out
}

fn refused(q0: &str, q1: &str, needle: &str) {
    match lower_with(&format!("{T}\n{q0};\n{q1};"), CatalogSource::InferredSeeded) {
        Err(FrontendError::Unsupported(m)) => assert!(m.contains(needle), "refused for {m:?}"),
        Err(e) => panic!("expected an Unsupported refusal mentioning {needle:?}, got {e}"),
        Ok(_) => panic!("expected a refusal mentioning {needle:?}, but it lowered"),
    }
}

#[test]
fn dropping_the_date_truncation_no_longer_lowers_identically() {
    // `ts::date = $1` is a day long; `ts = $1::date` is one instant, midnight.
    assert!(!identical(
        r#"SELECT "id" FROM "t" WHERE "ts"::date = $1::date"#,
        r#"SELECT "id" FROM "t" WHERE "ts" = $1::date"#,
    ));
    assert!(!identical(
        r#"SELECT "id" FROM "t" WHERE CAST("ts" AS DATE) = "d""#,
        r#"SELECT "id" FROM "t" WHERE "ts" = "d""#,
    ));
}

#[test]
fn a_date_plus_one_is_a_day_not_a_microsecond() {
    // Over integers `x < y + 1` is `x <= y`; here `d + 1` is the next day, so the two differ for
    // any mid-day timestamp. The `+ 1` has to stay on the DATE side of the conversion.
    for src in [CatalogSource::InferredSeeded, CatalogSource::Declared] {
        let v = lower(r#"SELECT "id" FROM "t" WHERE "ts" < "d" + 1"#, r#"SELECT "id" FROM "t" WHERE "ts" <= "d""#, src);
        let conv = &v["queries"][0]["project"]["source"]["filter"]["condition"]["operand"][1];
        assert_eq!(conv["operator"], "q_conv_date_timestamp", "{src:?}: {conv}");
        assert_eq!(conv["operand"][0]["operator"], "q_arith_add_date_integer");
        assert_eq!(conv["operand"][0]["type"], "DATE");
    }
    assert!(!identical(r#"SELECT "id" FROM "t" WHERE "d" < "ts""#, r#"SELECT "id" FROM "t" WHERE "d" + 1 <= "ts""#));
}

#[test]
fn casts_to_different_temporal_types_are_different_functions() {
    // One shared `qcast` symbol used to stand for all four.
    assert!(!identical(r#"SELECT "s"::date FROM "t""#, r#"SELECT "s"::timestamp FROM "t""#));
    assert!(!identical(r#"SELECT "s"::date FROM "t""#, r#"SELECT "s"::integer FROM "t""#));
    let ops = ops_of(r#"SELECT "s"::date FROM "t""#, r#"SELECT "s"::timestamp FROM "t""#, CatalogSource::InferredSeeded);
    assert!(ops.contains(&"q_conv_varchar_date".to_string()), "{ops:?}");
    assert!(ops.contains(&"q_conv_varchar_timestamp".to_string()), "{ops:?}");
}

#[test]
fn a_truncated_timestamp_is_not_restated_as_a_range() {
    // `ts::date = $1` against the range of day $1 differs at `ts = $1 = 'infinity'`: the truncation
    // holds, and `ts < ($1 + 1)::timestamp` does not, because `'infinity'::date + 1` is `infinity`.
    // So the two must not lower alike, for TIMESTAMP and TIMESTAMPTZ both.
    assert!(!identical(
        r#"SELECT "id" FROM "t" WHERE "ts"::date = $1"#,
        r#"SELECT "id" FROM "t" WHERE "ts" >= $1::date AND "ts" < $1::date + 1"#,
    ));
    assert!(!identical(
        r#"SELECT "id" FROM "t" WHERE "tz"::date = $1"#,
        r#"SELECT "id" FROM "t" WHERE "tz" >= $1::date AND "tz" < $1::date + 1"#,
    ));
    assert!(!identical(
        r#"SELECT "id" FROM "t" WHERE CAST("ts" AS date) <= $1::date"#,
        r#"SELECT "id" FROM "t" WHERE "ts" <= ($1::date)::timestamp"#,
    ));
}

#[test]
fn integer_reasoning_about_dates_is_not_available() {
    // Each pair differs at `d = 'infinity'`, where `d + 1` is `d`: the first on `d = $1 = infinity`,
    // the second because `infinity + 1 > infinity` is false. Neither may reach a prover as integer
    // addition, which is what would let it treat the two sides as equal.
    for (a, b) in [
        (r#"SELECT "id" FROM "t" WHERE "d" = $1"#, r#"SELECT "id" FROM "t" WHERE "d" >= $1 AND "d" < $1 + 1"#),
        (r#"SELECT "id" FROM "t" WHERE "d" + 1 > "d""#, r#"SELECT "id" FROM "t" WHERE "d" IS NOT NULL"#),
    ] {
        let ops = ops_of(a, b, CatalogSource::InferredSeeded);
        assert!(ops.contains(&"q_arith_add_date_integer".to_string()), "{ops:?}");
        assert!(!ops.contains(&"+".to_string()), "{ops:?}");
    }
}

#[test]
fn date_and_interval_arithmetic_are_functions() {
    let v = lower(r#"SELECT "d" + 1, "d" - "d" FROM "t""#, r#"SELECT "d" + 1, "d" - "d" FROM "t""#, CatalogSource::Declared);
    let target = &v["queries"][0]["project"]["target"];
    assert_eq!((target[0]["operator"].as_str(), target[0]["type"].as_str()), (Some("q_arith_add_date_integer"), Some("DATE")));
    assert_eq!((target[1]["operator"].as_str(), target[1]["type"].as_str()), (Some("q_arith_sub_date_date"), Some("INTEGER")));
    // `ts + dur - dur` is not `ts` when the interval counts months, so it must not reduce to it.
    // (Lowered as one plan: against `SELECT "ts"` the pair is refused, since `'1 mon' = '30 days'` and
    // the two add differently; see `tests/coarse_equality.rs`.)
    let q = r#"SELECT "ts" + "dur" - "dur" FROM "t""#;
    let ops = ops_of(q, q, CatalogSource::Declared);
    assert!(ops.contains(&"q_arith_add_timestamp_interval".to_string()), "{ops:?}");
    assert!(ops.contains(&"q_arith_sub_timestamp_interval".to_string()), "{ops:?}");
    assert!(!ops.contains(&"+".to_string()) && !ops.contains(&"-".to_string()), "{ops:?}");
}

#[test]
fn temporal_types_keep_their_names_in_the_ir() {
    let v = lower(r#"SELECT "tz" FROM "t""#, r#"SELECT "tz" FROM "t""#, CatalogSource::Declared);
    let types: Vec<&str> = v["schemas"][0]["types"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    // TIMESTAMPTZ leaves as TIMESTAMP (the prover keeps its order that way); the time zone lives in
    // the names of the conversions to and from it.
    assert_eq!(types, ["INTEGER", "TIMESTAMP", "DATE", "TIMESTAMP", "VARCHAR", "INTERVAL"]);
    let ops = ops_of(r#"SELECT "id" FROM "t" WHERE "tz" > "ts""#, r#"SELECT "id" FROM "t" WHERE "tz" > "ts""#, CatalogSource::Declared);
    assert!(ops.contains(&"q_conv_timestamp_timestamptz".to_string()), "{ops:?}");
}

#[test]
fn timestamptz_never_leaves_the_frontend_under_its_own_name() {
    // Every type position, the sort collation's included: a stray TIMESTAMPTZ would be an
    // equality-only sort to QED, an unknown type to sqleq-solver and `ANY` to the JVM bridge.
    for src in [CatalogSource::InferredSeeded, CatalogSource::Declared] {
        let q = r#"SELECT "tz", "tz" > "ts" FROM "t" ORDER BY "tz" DESC LIMIT 5"#;
        let s = lower(q, q, src).to_string();
        assert!(!s.contains("\"TIMESTAMPTZ\""), "{src:?}: {s}");
        assert!(s.contains("q_conv_timestamp_timestamptz"), "{src:?}: the conversion keeps the name");
    }
}

#[test]
fn ordering_within_one_temporal_type_needs_no_conversion() {
    let ops = ops_of(
        r#"SELECT "id" FROM "t" WHERE "ts" >= $1 AND "ts" < $2"#,
        r#"SELECT "id" FROM "t" WHERE $1 <= "ts" AND "ts" < $2"#,
        CatalogSource::InferredSeeded,
    );
    assert!(!ops.iter().any(|o| o.starts_with("q_conv_")), "{ops:?}");
}

#[test]
fn an_update_converts_to_the_column_type_as_postgres_does() {
    // Postgres casts an assigned value to its column's type, so these store the same thing.
    assert!(identical(
        r#"UPDATE "t" SET "ts" = $1::timestamptz WHERE "id" = $2"#,
        r#"UPDATE "t" SET "ts" = ($1::timestamptz)::timestamp WHERE "id" = $2"#,
    ));
    assert!(identical(r#"UPDATE "t" SET "d" = "ts""#, r#"UPDATE "t" SET "d" = "ts"::date"#));
    // ... while a value that differs in more than its spelling still differs.
    assert!(!identical(r#"UPDATE "t" SET "ts" = "d""#, r#"UPDATE "t" SET "ts" = "d" + 1"#));
    // A value the cast rewrite cannot type is left unwrapped, so two spellings of it still match.
    assert!(identical(
        r#"UPDATE "t" SET "ts" = CASE WHEN "id" = $1 OR "id" = $2 THEN (SELECT max("ts") FROM "t") ELSE $3 END"#,
        r#"UPDATE "t" SET "ts" = CASE WHEN "id" = ANY(ARRAY[$1, $2]) THEN (SELECT max("ts") FROM "t") ELSE $3 END"#,
    ));
}

#[test]
fn relation_shapes_that_would_mix_units_are_refused() {
    refused(r#"SELECT "d" FROM "t" UNION SELECT "ts" FROM "t""#, r#"SELECT "d" FROM "t""#, "set operation over columns of type DATE and TIMESTAMP");
    // A TIMESTAMP operand against a DATE column: Postgres promotes the subquery's column, and so does
    // the lowering (issue #92, item 4).
    let ops = ops_of(
        r#"SELECT "id" FROM "t" WHERE "ts" IN (SELECT "d" FROM "t")"#,
        r#"SELECT "id" FROM "t""#,
        CatalogSource::InferredSeeded,
    );
    assert!(ops.contains(&"q_conv_date_timestamp".to_string()), "{ops:?}");
    // A temporal column against an untyped parameter or a NULL is not two units; it lowers as the
    // INTEGER it replaces always did.
    let q = r#"SELECT "tz" FROM "t" UNION ALL SELECT $1 FROM "t" UNION ALL SELECT NULL FROM "t""#;
    assert!(identical(q, q));
    // The other direction is Postgres promoting the left operand, which the lowering can do.
    let ops = ops_of(
        r#"SELECT "id" FROM "t" WHERE "d" IN (SELECT "ts" FROM "t")"#,
        r#"SELECT "id" FROM "t""#,
        CatalogSource::InferredSeeded,
    );
    assert!(ops.contains(&"q_conv_date_timestamp".to_string()), "{ops:?}");
}

/// Every node of `v` whose operator is `name`, outermost first.
fn nodes<'a>(v: &'a Value, name: &str, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(m) => {
            if m.get("operator").and_then(Value::as_str) == Some(name) {
                out.push(v);
            }
            m.values().for_each(|x| nodes(x, name, out));
        }
        Value::Array(a) => a.iter().for_each(|x| nodes(x, name, out)),
        _ => {}
    }
}

/// The outermost call of `name` in the first query of `q` lowered against itself.
fn call(q: &str, name: &str, src: CatalogSource) -> Value {
    let v = lower(q, q, src);
    let mut out = Vec::new();
    nodes(&v["queries"][0], name, &mut out);
    (*out.first().unwrap_or_else(|| panic!("no {name} in {v}"))).clone()
}

fn operator(v: &Value) -> &str {
    v["operator"].as_str().unwrap_or("")
}

fn converts_nothing(call: &Value) -> bool {
    call["operand"].as_array().unwrap().iter().all(|o| !operator(o).starts_with("q_conv_"))
}

/// Issue #378. `COALESCE`, `NULLIF`, `GREATEST` and `LEAST` over temporal arguments were typed
/// opaque and their arguments left as written, so a timestamp met a timestamptz, both TIMESTAMP in
/// the plan, with no conversion between them. Postgres gives the call its arguments' common type and
/// converts each to it.
#[test]
fn a_call_that_returns_an_argument_converts_its_temporal_arguments() {
    for src in [CatalogSource::InferredSeeded, CatalogSource::Declared] {
        // A timestamptz, which leaves as TIMESTAMP: the timestamp is read in the session's zone.
        let c = call(r#"SELECT COALESCE("ts", "tz") FROM "t""#, "COALESCE", src);
        assert_eq!(c["type"], "TIMESTAMP", "{src:?}: {c}");
        assert_eq!(operator(&c["operand"][0]), "q_conv_timestamp_timestamptz", "{src:?}: {c}");
        assert!(!operator(&c["operand"][1]).starts_with("q_conv_"), "{src:?}: {c}");
        // The same with the arguments the other way round, and for the two calls that compare.
        let c = call(r#"SELECT COALESCE("tz", "ts") FROM "t""#, "COALESCE", src);
        assert_eq!(operator(&c["operand"][1]), "q_conv_timestamp_timestamptz", "{src:?}: {c}");
        let c = call(r#"SELECT GREATEST("d", "ts") FROM "t""#, "GREATEST", src);
        assert_eq!(c["type"], "TIMESTAMP", "{src:?}: {c}");
        assert_eq!(operator(&c["operand"][0]), "q_conv_date_timestamp", "{src:?}: {c}");
        let c = call(r#"SELECT LEAST("tz", "d") FROM "t""#, "LEAST", src);
        assert_eq!(operator(&c["operand"][1]), "q_conv_date_timestamptz", "{src:?}: {c}");
        // A NULL that states its type votes: this is a timestamp, not the date it was given.
        let c = call(r#"SELECT COALESCE("d", NULL::timestamp) FROM "t""#, "COALESCE", src);
        assert_eq!(c["type"], "TIMESTAMP", "{src:?}: {c}");
        assert_eq!(operator(&c["operand"][0]), "q_conv_date_timestamp", "{src:?}: {c}");
        // Arguments of one type are that type, with nothing converted.
        let c = call(r#"SELECT COALESCE("d", "d") FROM "t""#, "COALESCE", src);
        assert_eq!(c["type"], "DATE", "{src:?}: {c}");
        assert!(converts_nothing(&c), "{src:?}: {c}");
        // A call inside a call has a type the outer one reads: typed opaque, the inner call hid a
        // date from the timestamp beside it.
        let c = call(r#"SELECT COALESCE(COALESCE("d", "d"), "ts") FROM "t""#, "COALESCE", src);
        assert_eq!(c["type"], "TIMESTAMP", "{src:?}: {c}");
        assert_eq!(operator(&c["operand"][0]), "q_conv_date_timestamp", "{src:?}: {c}");
        assert_eq!(operator(&c["operand"][0]["operand"][0]), "COALESCE", "{src:?}: {c}");
    }
    // What the conversion buys: the date is not the timestamp `COALESCE` makes of it, and a date
    // compared with a `COALESCE` of dates meets it as a date: the only conversion is the literal's
    // own, where the opaque call had the date converted to its type (`q_conv_date_varbinary`).
    assert!(!identical(r#"SELECT COALESCE("d", NULL::timestamp) FROM "t""#, r#"SELECT "d" FROM "t""#));
    let ops = ops_of(
        r#"SELECT "id" FROM "t" WHERE COALESCE("d", "d") = DATE '1970-01-02'"#,
        r#"SELECT "id" FROM "t" WHERE DATE '1970-01-02' = COALESCE("d", "d")"#,
        CatalogSource::Declared,
    );
    assert!(ops.iter().all(|o| !o.starts_with("q_conv_") || o == "q_conv_varchar_date"), "{ops:?}");
}

/// `NULLIF` returns its first argument as it was given and compares at the common type, so it is
/// lowered only where that type is the first argument's (issue #378).
#[test]
fn nullif_over_two_temporal_types_keeps_its_first_arguments_type() {
    let q = r#"SELECT "id" FROM "t""#;
    refused(
        r#"SELECT NULLIF("ts", "tz") FROM "t""#,
        q,
        "NULLIF of a value of type TIMESTAMP against one of type TIMESTAMPTZ",
    );
    refused(r#"SELECT NULLIF("d", "ts") FROM "t""#, q, "NULLIF of a value of type DATE against one of type TIMESTAMP");
    for src in [CatalogSource::InferredSeeded, CatalogSource::Declared] {
        let c = call(r#"SELECT NULLIF("tz", "ts") FROM "t""#, "NULLIF", src);
        assert_eq!(c["type"], "TIMESTAMP", "{src:?}: {c}");
        assert!(!operator(&c["operand"][0]).starts_with("q_conv_"), "{src:?}: {c}");
        assert_eq!(operator(&c["operand"][1]), "q_conv_timestamp_timestamptz", "{src:?}: {c}");
        let c = call(r#"SELECT NULLIF("ts", "d") FROM "t""#, "NULLIF", src);
        assert_eq!(operator(&c["operand"][1]), "q_conv_date_timestamp", "{src:?}: {c}");
        let c = call(r#"SELECT NULLIF("d", "d") FROM "t""#, "NULLIF", src);
        assert_eq!(c["type"], "DATE", "{src:?}: {c}");
        assert!(converts_nothing(&c), "{src:?}: {c}");
    }
}

/// A temporal argument beside one of another kind leaves the call as it was: Postgres has no
/// common type for a timestamp and an interval, and the provers see two types.
#[test]
fn a_temporal_argument_beside_another_kind_leaves_the_call_opaque() {
    let c = call(r#"SELECT COALESCE("ts", "dur") FROM "t""#, "COALESCE", CatalogSource::Declared);
    assert_ne!(c["type"], "TIMESTAMP", "{c}");
    assert!(converts_nothing(&c), "{c}");
}
