// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! Lowerings that used to make two different queries look alike to a prover.
//!
//! Each "not identical" or "refused" test is a pair that is **not** equivalent in Postgres and used
//! to lower to byte-identical IR, or to IR a prover would read the wrong way. Each has a control
//! beside it that keeps the equivalent shape lowering as before. They do not run a prover; they pin
//! the lowering.

use serde_json::Value;
use sqleq::{lower_with, CatalogSource, FrontendError};

const T: &str = r#"create table "t" ("id" INTEGER, "a" INTEGER, "s" VARCHAR, "k" VARCHAR, "ts" TIMESTAMP, "c" VARBINARY, unique ("id"));"#;

fn lower(q0: &str, q1: &str, src: CatalogSource) -> Value {
    lower_with(&format!("{T}\n{q0};\n{q1};"), src).unwrap_or_else(|e| panic!("expected Ok, got {e}"))
}

/// Whether the pair lowers to byte-identical queries in the given catalog mode.
fn identical_in(q0: &str, q1: &str, src: CatalogSource) -> bool {
    let v = lower(q0, q1, src);
    v["queries"][0] == v["queries"][1]
}

/// The same, in the corpus runs' mode.
fn identical(q0: &str, q1: &str) -> bool {
    identical_in(q0, q1, CatalogSource::InferredSeeded)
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

fn ops_of(q0: &str, q1: &str) -> Vec<String> {
    let mut out = Vec::new();
    operators(&lower(q0, q1, CatalogSource::InferredSeeded), &mut out);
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
fn a_with_binding_named_like_the_dml_target_is_refused() {
    // The target names the table, so the first statement empties `t`.
    refused(
        "WITH t AS (SELECT * FROM t WHERE a = 1) DELETE FROM t",
        "DELETE FROM t WHERE a = 1",
        "WITH binding named like the DML target",
    );
    refused(
        "WITH t AS (SELECT id, 0 AS a, s, k, ts, c FROM t) UPDATE t SET a = a",
        "UPDATE t SET a = 0",
        "WITH binding named like the DML target",
    );
}

#[test]
fn a_typmod_on_a_parameter_cast_is_kept() {
    // `varchar(n)` truncates and `timestamp(p)` rounds, so the typmod is part of what is computed.
    assert!(!identical("SELECT id FROM t WHERE k = $1::varchar(2)", "SELECT id FROM t WHERE k = $1::varchar(3)"));
    assert!(!identical("SELECT id FROM t WHERE k = $1::text", "SELECT id FROM t WHERE k = $1::varchar(255)"));
    assert!(!identical("SELECT id FROM t WHERE ts = $1::timestamp(0)", "SELECT id FROM t WHERE ts = $1::timestamp"));
    // An unqualified cast over a parameter is still just its type.
    assert!(identical("SELECT id FROM t WHERE k = $1::varchar", "SELECT id FROM t WHERE k = $1"));
}

#[test]
fn a_typmod_on_a_literal_cast_is_kept() {
    assert!(!identical("SELECT id FROM t WHERE s = 'abc'::varchar(2)", "SELECT id FROM t WHERE s = 'abc'::varchar(3)"));
    assert!(!identical(
        "SELECT id FROM t WHERE ts = '2020-01-01 01:00:00.5'::timestamp(0)",
        "SELECT id FROM t WHERE ts = '2020-01-01 01:00:00.5'::timestamp"
    ));
    // One spelling on both sides is still one function.
    assert!(identical("SELECT id FROM t WHERE s = 'abc'::varchar(2)", "SELECT id FROM t WHERE s = 'abc'::VARCHAR(2)"));
}

#[test]
fn a_typmod_on_a_column_cast_is_kept_in_declared_mode() {
    let declared = CatalogSource::Declared;
    assert!(!identical_in("SELECT k::varchar(2) FROM t", "SELECT k::varchar(3) FROM t", declared));
    assert!(identical_in("SELECT k::varchar(2) FROM t", "SELECT k::VARCHAR(2) FROM t", declared));
}

#[test]
fn a_cast_to_an_array_type_is_not_the_identity() {
    // Every array is one opaque IR type, and a cast between equal IR types reads as the identity;
    // but `ys::int[]` parses each element of a `text[]`.
    let ddl = "CREATE TABLE u (id integer, s text, xs int[], ys text[]);";
    let q = "SELECT ys::int[], xs::text[], s::varchar(1), ys::varchar(1)[] FROM u";
    let v = lower_with(&format!("{ddl}\n{q};\n{q};"), CatalogSource::Declared)
        .unwrap_or_else(|e| panic!("expected Ok, got {e}"));
    let mut ops = Vec::new();
    operators(&v["queries"][0], &mut ops);
    assert!(!ops.iter().any(|o| o == "CAST"), "{ops:?}");
    // A scalar typmod and the same one on an array are two functions.
    for name in ["q_cast_int_array", "q_cast_text_array", "q_cast_varchar_1", "q_cast_varchar_1_array"] {
        assert!(ops.iter().any(|o| o == name), "{name} in {ops:?}");
    }
}

#[test]
fn two_columns_whose_names_differ_only_in_case_are_refused() {
    // Quoted names keep their case, so `"S"` and `"s"` are two columns; the catalog folds both.
    let ddl = r#"create table "u" ("id" INTEGER, "s" VARCHAR, "S" VARCHAR);"#;
    for src in [CatalogSource::Declared, CatalogSource::InferredSeeded] {
        match lower_with(&format!("{ddl}\nSELECT \"S\" FROM u;\nSELECT \"s\" FROM u;"), src) {
            Err(FrontendError::Unsupported(m)) => assert!(m.contains("up to case"), "{m}"),
            other => panic!("expected a refusal, got {other:?}"),
        }
    }
}

#[test]
fn a_set_returning_function_over_aggregates_is_refused() {
    refused(
        "SELECT jsonb_array_elements_text(jsonb_build_array(count(t.id), count(t.id))) FROM t",
        "SELECT DISTINCT jsonb_array_elements_text(jsonb_build_array(count(t.id), count(t.id))) FROM t",
        "set-returning function",
    );
}

#[test]
fn concatenation_over_an_opaque_operand_is_not_text_concatenation() {
    // Array `||` is not strict: `'{a}' || NULL` is `{a}`.
    let (q0, q1) = ("SELECT id FROM t WHERE (c || $1) IS NULL", "SELECT id FROM t WHERE c IS NULL OR $1 IS NULL");
    assert!(!identical(q0, q1));
    let ops = ops_of(q0, q1);
    assert!(!ops.iter().any(|o| o == "||"), "{ops:?}");
    assert!(ops.iter().any(|o| o.starts_with("q_op_concat_varbinary_")), "{ops:?}");
    // Text concatenation stays the native operator.
    assert!(ops_of("SELECT s || 'x' FROM t", "SELECT s || 'x' FROM t").iter().any(|o| o == "||"));
}

#[test]
fn a_quantified_like_pattern_is_refused() {
    // `NULL LIKE ALL('{}')` is TRUE, so the quantified form is not a strict `LIKE`.
    refused("SELECT id FROM t WHERE s LIKE ALL($1)", "SELECT id FROM t WHERE s LIKE $1", "LIKE ALL");
    refused("SELECT id FROM t WHERE s LIKE SOME($1)", "SELECT id FROM t WHERE s LIKE $1", "LIKE SOME");
    // Postgres's grammar quantifies `LIKE` and `ILIKE` only, so this one does not parse.
    let similar = format!("{T}\nSELECT id FROM t WHERE s SIMILAR TO ANY($1);\nSELECT id FROM t WHERE s LIKE $1;");
    assert!(matches!(lower_with(&similar, CatalogSource::InferredSeeded), Err(FrontendError::Parse(_))));
}

#[test]
fn any_over_an_array_of_opaque_elements_is_not_expanded() {
    // Over `ARRAY[c]` with `c` an array, `ANY` ranges over the leaves of the result.
    refused("SELECT id FROM t WHERE s = ANY(ARRAY[c])", "SELECT id FROM t", "with an element of opaque type");
    // Scalar elements still expand, exactly.
    assert!(identical("SELECT id FROM t WHERE k = ANY(ARRAY[$1, $2])", "SELECT id FROM t WHERE k = $1 OR k = $2"));
}

#[test]
fn an_array_column_is_opaque_in_inline_ddl() {
    let ddl = "CREATE TABLE u (id integer, xs int[], ys text[]);";
    let v = lower_with(&format!("{ddl}\nSELECT xs, ys FROM u;\nSELECT xs, ys FROM u;"), CatalogSource::Declared)
        .unwrap_or_else(|e| panic!("expected Ok, got {e}"));
    let types: Vec<&str> = v["schemas"][0]["types"].as_array().expect("types").iter().filter_map(|t| t.as_str()).collect();
    assert_eq!(types, ["INTEGER", "VARBINARY", "VARBINARY"], "{v}");
}

#[test]
fn only_in_a_table_reference_is_never_a_table_named_only() {
    // sqlparser read `FROM ONLY "t"` as a table named ONLY aliased `t`, which then resolved to a
    // table or CTE named `only`: two different queries, one IR (#190). It reads the marker now, and
    // `ONLY "t"` is the table `t`, where it is read at all.
    let ddl = r#"create table "t" ("a" INTEGER, "b" INTEGER); create table "only" ("a" INTEGER, "b" INTEGER);"#;
    let modes = [CatalogSource::Declared, CatalogSource::InferredSeeded, CatalogSource::Inferred];
    // Named by `ONLY` alone, `t` is read, and is no table named `only`.
    let src = format!("{ddl}
SELECT \"a\" FROM ONLY \"t\";
SELECT \"a\" FROM \"only\";");
    for mode in modes {
        let v = lower_with(&src, mode).unwrap_or_else(|e| panic!("{mode:?}: expected Ok, got {e}"));
        assert_ne!(v["queries"][0], v["queries"][1], "{mode:?}: {v}");
        let schemas = v["schemas"].as_array().expect("schemas");
        let mut names: Vec<&str> = schemas.iter().filter_map(|s| s["name"].as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["only", "t"], "{mode:?}: {v}");
    }
    assert!(!sqleq::reflexive(&src));
    // Beside a reference to `t` without it, `ONLY` is refused.
    let mixed = [
        (r#"SELECT "a" FROM "t" JOIN ONLY "t" ON true"#, r#"SELECT "a" FROM "t" JOIN "only" ON true"#),
        (r#"SELECT "a" FROM "t" WHERE EXISTS (SELECT 1 FROM ONLY "t")"#, r#"SELECT "a" FROM "t" WHERE EXISTS (SELECT 1 FROM "only")"#),
        (r#"INSERT INTO "t" SELECT * FROM ONLY "t""#, r#"INSERT INTO "t" SELECT * FROM "only""#),
    ];
    for (a, b) in mixed {
        let src = format!("{ddl}
{a};
{b};");
        for mode in modes {
            match lower_with(&src, mode) {
                Err(FrontendError::Unsupported(m)) => assert!(m.contains("ONLY in a table reference"), "{a}: {m}"),
                other => panic!("{a} ({mode:?}): expected the ONLY refusal, got {other:?}"),
            }
        }
        assert!(!sqleq::reflexive(&src), "{a}: reflexive");
    }
    // A statement that writes `ONLY "t"` writes `t`, and one that writes `"only"` another table.
    let written = [
        (r#"UPDATE ONLY "t" SET "a" = 1"#, r#"UPDATE "only" SET "a" = 1"#),
        (r#"DELETE FROM ONLY "t" WHERE "a" = 1"#, r#"DELETE FROM "only" WHERE "a" = 1"#),
    ];
    for (a, b) in written {
        let src = format!("{ddl}
{a};
{b};");
        for mode in modes {
            match lower_with(&src, mode) {
                Err(FrontendError::Unsupported(m)) => assert!(m.contains("target t and only"), "{a}: {m}"),
                other => panic!("{a} ({mode:?}): expected a refusal of the two targets, got {other:?}"),
            }
        }
        assert!(!sqleq::reflexive(&src), "{a}: reflexive");
    }
    // With no DDL at all, `ONLY t` and `ONLY u` were one table named ONLY.
    let infer = "SELECT \"a\" FROM ONLY \"t\";\nSELECT \"a\" FROM ONLY \"u\";";
    assert!(matches!(lower_with(infer, CatalogSource::Inferred), Err(FrontendError::Unsupported(_))));
    // A CTE named `only` captured the reference the same way.
    let cte = r#"create table "t" ("a" INTEGER);
WITH "only" AS (SELECT 1 AS "a") SELECT "a" FROM ONLY "t";
WITH "only" AS (SELECT 1 AS "a") SELECT "a" FROM "only";"#;
    let v = lower_with(cte, CatalogSource::Declared).unwrap_or_else(|e| panic!("expected Ok, got {e}"));
    assert_ne!(v["queries"][0], v["queries"][1], "{v}");
    assert!(!sqleq::reflexive(cte));
    // Controls: a quoted name is a table, and the DDL's own `ALTER TABLE ONLY` is still read.
    let quoted = format!("{ddl}\nSELECT \"a\" FROM \"only\";\nSELECT \"a\" FROM \"only\" WHERE true;");
    assert!(lower_with(&quoted, CatalogSource::Declared).is_ok());
    let alter = r#"create table "t" ("a" INTEGER, "b" INTEGER); ALTER TABLE ONLY "t" ADD PRIMARY KEY ("a");
SELECT DISTINCT "a" FROM "t";
SELECT "a" FROM "t";"#;
    let v = lower_with(alter, CatalogSource::Declared).unwrap_or_else(|e| panic!("expected Ok, got {e}"));
    assert_eq!(v["schemas"][0]["key"], serde_json::json!([[0]]), "{v}");
}

#[test]
fn only_is_read_where_every_reference_to_the_table_says_it() {
    // `ONLY t` reads the rows of `t` itself, and `t` those of the tables that inherit from it
    // too. The frontend has one relation for a table, so `ONLY t` is read only in a pair that
    // names the table no other way: such a pair is over one relation, the rows of `t` itself.
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER); \
               CREATE TABLE u (id INTEGER PRIMARY KEY, t_id INTEGER);";
    let lowered = |a: &str, b: &str, mode: CatalogSource| {
        lower_with(&format!("{ddl}\n{a};\n{b};"), mode)
            .unwrap_or_else(|e| panic!("{a} ({mode:?}): expected Ok, got {e}"))
    };
    let refused = |ddl: &str, a: &str, b: &str, needle: &str| {
        for mode in [CatalogSource::Declared, CatalogSource::InferredSeeded, CatalogSource::Inferred] {
            match lower_with(&format!("{ddl}\n{a};\n{b};"), mode) {
                Err(FrontendError::Unsupported(m)) => assert!(m.contains(needle), "{a} ({mode:?}): {m}"),
                other => panic!("{a} ({mode:?}): expected a refusal mentioning {needle:?}, got {other:?}"),
            }
        }
    };
    for mode in [CatalogSource::Declared, CatalogSource::InferredSeeded, CatalogSource::Inferred] {
        // The plan is the bare table's, key and all, under every spelling of the marker.
        let bare = lowered("SELECT a FROM t WHERE id = 1", "SELECT x.a FROM t x WHERE x.id = 1", mode);
        for (a, b) in [
            ("SELECT a FROM ONLY t WHERE id = 1", "SELECT x.a FROM ONLY t x WHERE x.id = 1"),
            ("SELECT a FROM ONLY (t) WHERE id = 1", "SELECT x.a FROM ONLY t AS x WHERE x.id = 1"),
        ] {
            assert_eq!(lowered(a, b, mode), bare, "{a} ({mode:?})");
        }
        // Another table of the pair is named as it is.
        let joined = lowered(
            "SELECT t.a FROM ONLY t JOIN u ON u.t_id = t.id",
            "SELECT t.a FROM u JOIN ONLY t ON u.t_id = t.id",
            mode,
        );
        let bare =
            lowered("SELECT t.a FROM t JOIN u ON u.t_id = t.id", "SELECT t.a FROM u JOIN t ON u.t_id = t.id", mode);
        assert_eq!(joined, bare, "{mode:?}");
        // `t *` is `t`, beside `t` or alone.
        let star = lowered("SELECT a FROM t * WHERE id = 1", "SELECT x.a FROM t x WHERE x.id = 1", mode);
        assert_eq!(star["queries"][0], star["queries"][1], "{mode:?}: {star}");
    }
    // A statement that writes `ONLY t` writes the rows of `t` itself.
    let dml = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER);";
    for (a, b, bare_a, bare_b) in [
        (
            "DELETE FROM ONLY t WHERE id = $1",
            "DELETE FROM ONLY t x WHERE x.id = $1",
            "DELETE FROM t WHERE id = $1",
            "DELETE FROM t x WHERE x.id = $1",
        ),
        (
            "UPDATE ONLY t SET a = $2 WHERE id = $1",
            "UPDATE ONLY t AS x SET a = $2 WHERE x.id = $1",
            "UPDATE t SET a = $2 WHERE id = $1",
            "UPDATE t AS x SET a = $2 WHERE x.id = $1",
        ),
    ] {
        let only = lower_with(&format!("{dml}\n{a};\n{b};"), CatalogSource::InferredSeeded)
            .unwrap_or_else(|e| panic!("{a}: {e}"));
        let bare = lower_with(&format!("{dml}\n{bare_a};\n{bare_b};"), CatalogSource::InferredSeeded).expect("lowers");
        assert_eq!(only, bare, "{a}");
    }

    // Beside a reference without it, in the same statement or the other one, in any spelling of
    // the table's name, as the target of an `INSERT`, which cannot say `ONLY`, and as a `TABLE t`,
    // which is no table reference to the parser.
    for (a, b) in [
        ("SELECT a FROM ONLY t", "SELECT a FROM t"),
        ("SELECT a FROM t", "SELECT a FROM ONLY t"),
        ("SELECT x.a FROM ONLY t x JOIN t y ON x.id = y.id", "SELECT a FROM ONLY t"),
        ("SELECT a FROM ONLY t WHERE id IN (SELECT id FROM t)", "SELECT a FROM ONLY t"),
        ("SELECT a FROM ONLY t", "SELECT a FROM public.t"),
        ("SELECT a FROM ONLY t", "SELECT a FROM t *"),
        ("DELETE FROM ONLY t WHERE id = 1", "DELETE FROM t WHERE id = 1"),
        ("UPDATE ONLY t SET a = 1", "UPDATE t SET a = 1"),
        ("INSERT INTO t SELECT id + 1, a FROM ONLY t", "INSERT INTO t SELECT id + 1, a FROM ONLY t WHERE true"),
        ("WITH t AS (SELECT 1 AS a) SELECT a FROM t", "SELECT a FROM ONLY t"),
        ("SELECT id FROM ONLY t WHERE id IN (TABLE t)", "SELECT id FROM ONLY t"),
        ("SELECT id FROM ONLY t", "SELECT id FROM ONLY t WHERE id IN (SELECT 1 UNION ALL TABLE t)"),
    ] {
        refused(ddl, a, b, "ONLY in a table reference to t beside a reference to t without it");
    }
    // A partitioned table holds no row of its own.
    let partitioned = "CREATE TABLE p (id INTEGER, a INTEGER) PARTITION BY RANGE (id); \
                       CREATE TABLE p1 PARTITION OF p FOR VALUES FROM (0) TO (10);";
    refused(partitioned, "SELECT a FROM ONLY p", "SELECT a FROM ONLY p WHERE true", "which is partitioned");
    refused(partitioned, "DELETE FROM ONLY p", "DELETE FROM ONLY p WHERE true", "which is partitioned");
    // A name the DDL declares no table by: none at all, a view's, a CTE's.
    refused(ddl, "SELECT a FROM ONLY w", "SELECT a FROM ONLY w WHERE true", "declares no table by");
    let view = "CREATE TABLE t (id INTEGER, a INTEGER); CREATE VIEW v AS SELECT * FROM t;";
    refused(view, "SELECT a FROM ONLY v", "SELECT a FROM ONLY v WHERE true", "declares no table by");
    let with = "WITH x AS (SELECT 1 AS a) SELECT a FROM";
    refused(ddl, &format!("{with} ONLY x"), &format!("{with} x"), "ONLY in a table reference");

    // A table another inherits from is read by `ONLY` as any table is, with what the catalog
    // keeps of it: no key, since a scan of it without `ONLY` reads its children's rows too.
    let family = "CREATE TABLE p (id INTEGER PRIMARY KEY, a INTEGER); CREATE TABLE c (x INTEGER) INHERITS (p);";
    let keyed = format!("{family}\nSELECT DISTINCT id FROM ONLY p;\nSELECT id FROM ONLY p;");
    let v = lower_with(&keyed, CatalogSource::Declared)
        .unwrap_or_else(|e| panic!("expected Ok, got {e}"));
    assert_eq!(v["schemas"][0]["key"], serde_json::json!([]), "{v}");
    assert_ne!(v["queries"][0], v["queries"][1], "{v}");

    // Neither marker makes a pair one query to the comparison of the two texts, which has no
    // catalog to read one with.
    for (a, b) in [("SELECT a FROM ONLY t", "SELECT a FROM t"), ("SELECT a FROM ONLY t", "SELECT a FROM ONLY t")] {
        assert!(!sqleq::reflexive(&format!("{ddl}\n{a};\n{b};")), "{a} / {b}");
    }
}

#[test]
fn isnull_is_the_null_test_and_never_an_alias() {
    // sqlparser has no `ISNULL`: after a select item it read the word as an alias, so
    // `SELECT q ISNULL` was `SELECT q AS isnull`, one plan with `SELECT q` (#324).
    let ddl = r#"create table "t" ("a" INTEGER, "p" BOOLEAN, "q" BOOLEAN);"#;
    let modes = [CatalogSource::Declared, CatalogSource::InferredSeeded, CatalogSource::Inferred];
    let two = [
        (r#"SELECT "q" ISNULL FROM "t""#, r#"SELECT "q" FROM "t""#),
        (r#"SELECT "a" isnull FROM "t""#, r#"SELECT "a" FROM "t""#),
        (r#"SELECT "p" AND "q" ISNULL FROM "t""#, r#"SELECT "p" AND "q" FROM "t""#),
        (r#"SELECT DISTINCT "q" ISNULL FROM "t""#, r#"SELECT DISTINCT "q" FROM "t""#),
        (
            r#"SELECT "x" FROM (SELECT "q" ISNULL FROM "t") AS "s"("x")"#,
            r#"SELECT "x" FROM (SELECT "q" FROM "t") AS "s"("x")"#,
        ),
    ];
    for (a, b) in two {
        let src = format!("{ddl}\n{a};\n{b};");
        for mode in modes {
            let v = lower_with(&src, mode).unwrap_or_else(|e| panic!("{a} ({mode:?}): expected Ok, got {e}"));
            assert_ne!(v["queries"][0], v["queries"][1], "{a} ({mode:?}): one plan");
        }
        assert!(!sqleq::reflexive(&src), "{a}: reflexive");
    }
    // It is the test `IS NULL` is, wherever Postgres reads it: one plan with that spelling.
    let one = [
        (r#"SELECT "q" ISNULL FROM "t""#, r#"SELECT "q" IS NULL FROM "t""#),
        (r#"SELECT "a" FROM "t" WHERE "p" AND "q" ISNULL"#, r#"SELECT "a" FROM "t" WHERE "p" AND "q" IS NULL"#),
        (
            r#"SELECT "a" FROM "t" WHERE ("a" = 1 AND "q" isnull)"#,
            r#"SELECT "a" FROM "t" WHERE ("a" = 1 AND "q" IS NULL)"#,
        ),
        (r#"SELECT coalesce("q" ISNULL, false) FROM "t""#, r#"SELECT coalesce("q" IS NULL, false) FROM "t""#),
    ];
    for (a, b) in one {
        let src = format!("{ddl}\n{a};\n{b};");
        for mode in modes {
            let v = lower_with(&src, mode).unwrap_or_else(|e| panic!("{a} ({mode:?}): expected Ok, got {e}"));
            assert_eq!(v["queries"][0], v["queries"][1], "{a} ({mode:?}): two plans");
        }
        assert!(sqleq::reflexive(&src), "{a}: not reflexive");
    }
    // `ISNULL`, `NOTNULL` and `IS` share one level of Postgres's grammar, which does not associate:
    // one directly over another is not Postgres, and is refused as two `IS` are.
    let chained = format!("{ddl}\nSELECT \"q\" NOTNULL ISNULL FROM \"t\";\nSELECT \"q\" NOTNULL FROM \"t\";");
    assert!(matches!(lower_with(&chained, CatalogSource::Inferred), Err(FrontendError::Unsupported(_))));
    assert!(!sqleq::reflexive(&chained));
    // Where Postgres reads a name, it stays one: a label after `AS`, a column after a dot, a name
    // in quotes. A function of that name is a call.
    let named = r#"create table "t" ("a" INTEGER, "isnull" INTEGER);
SELECT "a" AS isnull, "t".isnull, "isnull" FROM "t";
SELECT "a" AS "isnull", "t"."isnull", "isnull" FROM "t";"#;
    let v = lower_with(named, CatalogSource::Declared).unwrap_or_else(|e| panic!("expected Ok, got {e}"));
    assert_eq!(v["queries"][0], v["queries"][1], "{v}");
    let call = format!("{ddl}\nSELECT isnull(\"a\") FROM \"t\";\nSELECT \"a\" IS NULL FROM \"t\";");
    let v = lower_with(&call, CatalogSource::Declared).unwrap_or_else(|e| panic!("expected Ok, got {e}"));
    assert_ne!(v["queries"][0], v["queries"][1], "{v}");
}

#[test]
fn a_keyword_postgres_does_not_take_for_a_label_is_never_an_alias() {
    // After a select item sqlparser takes any word it does not know there for an alias. Postgres
    // takes one of these for the rest of the expression: `nchar varying` is `varchar`, which keeps
    // the string, and `"s"::nchar` keeps its first character (#324).
    let ddl = r#"create table "t" ("a" INTEGER, "s" TEXT);"#;
    for (a, b, word) in [
        (r#"SELECT "s"::nchar varying FROM "t""#, r#"SELECT "s"::nchar FROM "t""#, "varying"),
        (r#"SELECT "s"::nchar VARYING FROM "t""#, r#"SELECT "s"::nchar FROM "t""#, "VARYING"),
        (
            r#"SELECT "a" FROM (SELECT "s"::nchar varying FROM "t") AS "x"("a")"#,
            r#"SELECT "a" FROM (SELECT "s"::nchar FROM "t") AS "x"("a")"#,
            "varying",
        ),
        (r#"DELETE FROM "t" RETURNING "s"::nchar varying"#, r#"DELETE FROM "t" RETURNING "s"::nchar"#, "varying"),
    ] {
        let src = format!("{ddl}\n{a};\n{b};");
        for mode in [CatalogSource::Declared, CatalogSource::InferredSeeded, CatalogSource::Inferred] {
            match lower_with(&src, mode) {
                Err(FrontendError::Unsupported(m)) => {
                    assert!(m.contains(&format!("`{word}` after a select item with no AS")), "{a}: {m}")
                }
                other => panic!("{a} ({mode:?}): expected the label refusal, got {other:?}"),
            }
        }
        assert!(!sqleq::reflexive(&src), "{a}: reflexive");
    }
    // Controls. After `AS` each of the words is a label, to Postgres too; in quotes it is a name;
    // and a word that may be a bare label is one.
    for q in [
        r#"SELECT "a" AS year, "a" AS varying, "a" AS filter, "a" AS "over" FROM "t""#,
        r#"SELECT "a" "year", "a" name, "a" value FROM "t""#,
        r#"UPDATE "t" SET "a" = 1 RETURNING "a" AS day"#,
    ] {
        let src = format!("{ddl}\n{q};\n{q};");
        for mode in [CatalogSource::Declared, CatalogSource::InferredSeeded] {
            assert!(lower_with(&src, mode).is_ok(), "{q} ({mode:?}): {:?}", lower_with(&src, mode));
        }
    }
}

/// The guard's refusal (#420), or `None` for any other answer.
fn reserved_name_refusal(src: &str, mode: CatalogSource) -> Option<String> {
    match lower_with(src, mode) {
        Err(FrontendError::Unsupported(m)) if m.contains("where the frontend's parser reads a name") => Some(m),
        _ => None,
    }
}

#[test]
fn a_reserved_word_is_never_a_name() {
    // `and`, `or`, `like` and `ilike` may be bare column labels, so Postgres reads
    // `SELECT true and FROM t` as `SELECT true AS "and" FROM t`. sqlparser read the label as the
    // operator and `FROM` as its right operand, a column, which an enclosing query can supply; the
    // subquery then lowered over no table, and `EXISTS` of it was true on an empty `t` (#420).
    let ddl = r#"create table "t" ("a" INTEGER); create table "u" ("k" INTEGER, "from" BOOLEAN, "where" TEXT);"#;
    let plain = r#"SELECT "k" FROM "u""#;
    for q in [
        r#"SELECT "k" FROM "u" WHERE EXISTS (SELECT true and FROM "t")"#,
        r#"SELECT "k" FROM "u" WHERE EXISTS (SELECT true or FROM "t")"#,
        r#"SELECT "k" FROM "u" WHERE EXISTS (SELECT 'a' like FROM "t")"#,
        r#"SELECT "k" FROM "u" WHERE EXISTS (SELECT 'a' ilike FROM "t")"#,
        r#"SELECT "k" FROM "u" WHERE EXISTS (SELECT TRUE AND FROM "t")"#,
        r#"SELECT true and FROM "t""#,
        r#"SELECT from FROM "u""#,
        r#"SELECT "k" FROM "u" WHERE from"#,
        r#"SELECT "k" FROM "u" WHERE from.x = 1"#,
        r#"UPDATE "u" SET "k" = 1 WHERE from"#,
        r#"DELETE FROM "u" WHERE where = 'a'"#,
    ] {
        for (a, b) in [(q, plain), (plain, q)] {
            let src = format!("{ddl}\n{a};\n{b};");
            for mode in [CatalogSource::Declared, CatalogSource::InferredSeeded, CatalogSource::Inferred] {
                assert!(lower_with(&src, mode).is_err(), "{q} ({mode:?}) lowered");
            }
            assert!(!sqleq::reflexive(&src), "{q}: reflexive");
        }
    }
    // The four that lowered are refused by name.
    for item in ["true and", "true or", "'a' like", "'a' ilike"] {
        let src = format!("{ddl}\nSELECT \"k\" FROM \"u\" WHERE EXISTS (SELECT {item} FROM \"t\");\n{plain};");
        let m = reserved_name_refusal(&src, CatalogSource::InferredSeeded);
        assert!(m.as_deref().is_some_and(|m| m.contains("an unquoted `from`")), "{item}: {m:?}");
    }

    // No reserved word but the ones that are a value by themselves is read as a column, in the
    // select list or in a condition, whatever the table calls its columns.
    const VALUES: [&str; 16] = [
        "current_catalog", "current_date", "current_role", "current_schema", "current_time", "current_timestamp",
        "current_user", "default", "false", "localtime", "localtimestamp", "null", "session_user", "system_user",
        "true", "user",
    ];
    const RESERVED: [&str; 101] = [
        "all", "analyse", "analyze", "and", "any", "array", "as", "asc", "asymmetric", "authorization", "binary",
        "both", "case", "cast", "check", "collate", "collation", "column", "concurrently", "constraint", "create",
        "cross", "current_catalog", "current_date", "current_role", "current_schema", "current_time",
        "current_timestamp", "current_user", "default", "deferrable", "desc", "distinct", "do", "else", "end",
        "except", "false", "fetch", "for", "foreign", "freeze", "from", "full", "grant", "group", "having", "ilike",
        "in", "initially", "inner", "intersect", "into", "is", "isnull", "join", "lateral", "leading", "left", "like",
        "limit", "localtime", "localtimestamp", "natural", "not", "notnull", "null", "offset", "on", "only", "or",
        "order", "outer", "overlaps", "placing", "primary", "references", "returning", "right", "select",
        "session_user", "similar", "some", "symmetric", "system_user", "table", "tablesample", "then", "to",
        "trailing", "true", "union", "unique", "user", "using", "variadic", "verbose", "when", "where", "window",
        "with",
    ];
    for word in RESERVED.iter().filter(|w| !VALUES.contains(w)) {
        let ddl = format!(r#"create table "t" ("a" INTEGER, "{word}" INTEGER);"#);
        for q in [format!(r#"SELECT {word} FROM "t""#), format!(r#"SELECT "a" FROM "t" WHERE {word} = 1"#)] {
            // `SELECT ALL FROM t` and `SELECT DISTINCT FROM t` are selects of no column, to both.
            if q.starts_with("SELECT all FROM") || q.starts_with("SELECT distinct FROM") {
                continue;
            }
            let src = format!("{ddl}\n{q};\nSELECT \"a\" FROM \"t\";");
            assert!(lower_with(&src, CatalogSource::Declared).is_err(), "{q} lowered");
        }
    }
    // A value word is not a name the parser made up, and this guard leaves it to its own rules.
    for word in VALUES {
        let ddl = format!(r#"create table "t" ("a" INTEGER, "{word}" INTEGER);"#);
        let src = format!("{ddl}\nSELECT {word} FROM \"t\";\nSELECT {word} FROM \"t\";");
        assert_eq!(reserved_name_refusal(&src, CatalogSource::Declared), None, "{word}");
    }

    // Controls: in quotes the word is a name, after a `.` any word is one, and a keyword in its
    // own place is no name at all.
    let ddl = r#"create table "u" ("k" INTEGER, "from" BOOLEAN, "end" INTEGER);"#;
    for q in [
        r#"SELECT "from" FROM "u""#,
        r#"SELECT "u"."from" FROM "u""#,
        r#"SELECT x.from FROM "u" AS x"#,
        r#"SELECT "k" FROM "u" WHERE "from" AND "k" IN (1, 2) OR "k" IS NOT NULL"#,
        r#"SELECT CASE WHEN "k" > 0 THEN 1 ELSE 2 END FROM "u""#,
        r#"SELECT "end" FROM "u""#,
        r#"SELECT "k" AS "end" FROM "u""#,
        r#"SELECT ALL "k" FROM "u""#,
        r#"SELECT CAST("k" AS TEXT) FROM "u" WHERE "k" BETWEEN 1 AND 2 ORDER BY 1 DESC LIMIT 3"#,
    ] {
        let src = format!("{ddl}\n{q};\n{q};");
        for mode in [CatalogSource::Declared, CatalogSource::InferredSeeded] {
            assert!(lower_with(&src, mode).is_ok(), "{q} ({mode:?}): {:?}", lower_with(&src, mode));
        }
    }
}

#[test]
fn the_text_is_read_to_its_end() {
    // Postgres takes `end` for a column label: `SELECT 1 end FROM t` is `SELECT 1 AS "end" FROM t`,
    // a row for each row of `t`. sqlparser's statement loop stopped at the word and returned
    // `SELECT 1`, which is one plan with the other side, and dropped whatever came after (#420).
    let ddl = r#"create table "t" ("a" INTEGER);"#;
    for (a, b) in [
        ("SELECT 1", r#"SELECT 1 end FROM "t""#),
        (r#"SELECT 1 end FROM "t""#, "SELECT 1"),
        ("SELECT 1", r#"SELECT 1 END FROM "t""#),
    ] {
        let src = format!("{ddl}\n{a};\n{b};");
        for mode in [CatalogSource::Declared, CatalogSource::InferredSeeded, CatalogSource::Inferred] {
            assert!(lower_with(&src, mode).is_err(), "{a} / {b} ({mode:?}) lowered");
        }
        assert!(!sqleq::reflexive(&src), "{a} / {b}: reflexive");
    }
    // The refusal names the word, and a statement after it is not lost on the way.
    let src = format!("{ddl}\nSELECT 1;\nSELECT 1 end FROM \"t\";\nSELECT 2;\nSELECT 3;");
    match lower_with(&src, CatalogSource::Declared) {
        Err(FrontendError::Unsupported(m)) => assert!(m.contains("end of statement, found: end"), "{m}"),
        other => panic!("expected the parser's refusal, got {other:?}"),
    }
    // Controls: the label after `AS` or in quotes, and the `END` that closes a `CASE`.
    for q in [
        r#"SELECT 1 AS "end" FROM "t""#,
        r#"SELECT 1 "end" FROM "t""#,
        r#"SELECT CASE WHEN "a" > 0 THEN 1 END FROM "t""#,
    ] {
        let src = format!("{ddl}\n{q};\n{q};");
        let got = lower_with(&src, CatalogSource::Declared);
        assert!(got.is_ok(), "{q}: {got:?}");
    }
}

#[test]
fn a_regex_match_is_never_regrouped_around_the_operator_beside_it() {
    // sqlparser ranks `~` with the comparisons and Postgres with `||`, so `s ~ r || 'a'`, which is
    // `(s ~ r) || 'a'` to Postgres, was one plan with `s ~ (r || 'a')` (#325).
    let ddl = r#"create table "t" ("id" INTEGER, "p" BOOLEAN, "s" TEXT, "r" TEXT);"#;
    let modes = [CatalogSource::Declared, CatalogSource::InferredSeeded, CatalogSource::Inferred];
    for (a, b) in [
        (r#"SELECT "s" ~ "r" || 'a' FROM "t""#, r#"SELECT "s" ~ ("r" || 'a') FROM "t""#),
        (r#"SELECT "s" !~ "r" || 'a' FROM "t""#, r#"SELECT "s" !~ ("r" || 'a') FROM "t""#),
        (r#"SELECT "s" ~* "r" || 'a' FROM "t""#, r#"SELECT "s" ~* ("r" || 'a') FROM "t""#),
        (r#"SELECT "s" !~* "r" || 'a' FROM "t""#, r#"SELECT "s" !~* ("r" || 'a') FROM "t""#),
        (r#"SELECT ("s" ~ "r" || 'a')::text FROM "t""#, r#"SELECT ("s" ~ ("r" || 'a'))::text FROM "t""#),
        // The comparison on the left: `p = (s ~ r)` to Postgres, `(p = s) ~ r` to the parser.
        (r#"SELECT "id" FROM "t" WHERE "p" = "s" ~ "r""#, r#"SELECT "id" FROM "t" WHERE ("p" = "s") ~ "r""#),
    ] {
        let src = format!("{ddl}\n{a};\n{b};");
        for mode in modes {
            match lower_with(&src, mode) {
                Err(FrontendError::Unsupported(m)) => assert!(m.contains("regular-expression operator"), "{a}: {m}"),
                other => panic!("{a} ({mode:?}): expected the precedence refusal, got {other:?}"),
            }
        }
        assert!(!sqleq::reflexive(&src), "{a}: reflexive");
    }
    // Controls: the groupings both parsers agree on, and the ones parentheses state, still lower.
    for q in [
        r#"SELECT "id" FROM "t" WHERE "s" || 'x' ~ "r""#,
        r#"SELECT "id" FROM "t" WHERE "s" ~ ("r" || 'a')"#,
        r#"SELECT ("s" ~ "r") || 'a' FROM "t""#,
        r#"SELECT "id" FROM "t" WHERE "p" = ("s" ~ "r")"#,
        r#"SELECT "id" FROM "t" WHERE "id" = 1 AND "s" ~ "r""#,
        r#"SELECT "id" FROM "t" WHERE NOT "s" ~ "r""#,
    ] {
        let src = format!("{ddl}\n{q};\n{q};");
        for mode in [CatalogSource::Declared, CatalogSource::InferredSeeded] {
            assert!(lower_with(&src, mode).is_ok(), "{q} ({mode:?}): {:?}", lower_with(&src, mode));
        }
    }
}

#[test]
fn double_equals_is_not_read_as_equality() {
    // Postgres has no `==`: it is an operator a schema may define, or an error. sqlparser reads `=`.
    let src = r#"create table "t" ("a" INTEGER, "b" INTEGER);
SELECT "a" FROM "t" WHERE "a" == "b";
SELECT "a" FROM "t" WHERE "a" = "b";"#;
    for mode in [CatalogSource::Declared, CatalogSource::InferredSeeded, CatalogSource::Inferred] {
        match lower_with(src, mode) {
            Err(FrontendError::Unsupported(m)) => assert!(m.contains("the operator `==`"), "{m}"),
            other => panic!("({mode:?}): expected the `==` refusal, got {other:?}"),
        }
    }
    assert!(!sqleq::reflexive(src));
}
