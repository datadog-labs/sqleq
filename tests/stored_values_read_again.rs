// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! A value an `UPDATE` or an `INSERT` stores is compared by `=`, which calls `2.0` and `2.00` one
//! value. That is the claim as long as nothing reads the stored value again. Two things do, by
//! more than `=` (issue #534): a `RETURNING` expression, which the reductions drop where both
//! sides share the list, and a generated column, which Postgres computes anew from the row. So
//! `SET n = 2.0 RETURNING n::text` returns `'2.0'` where `SET n = 2.00 RETURNING n::text` returns
//! `'2.00'`, and the plans said one thing of both.
//!
//! Each "refused" pair here used to lower to a plan a prover proves. Each pair that lowers reads
//! the stored value through `q_exact_<type>`, a function of its spelling, or stores it where
//! nothing reads it again. They do not run a prover; they pin the lowering.
//!
//! The last test is issue #535: the whole row of an `UPDATE`'s `FROM` relation in `RETURNING`.

use serde_json::Value;
use sqleq::{lower_with, CatalogSource, FrontendError};

const DDL: &str = r#"
create table "t" ("id" INTEGER PRIMARY KEY, "s" TEXT, "n" NUMERIC, "m" NUMERIC, "n2" NUMERIC(10,2),
    "f" DOUBLE PRECISION, "i" INTEGER);
create table "g" ("k" INTEGER, "n" NUMERIC, "m" NUMERIC, "s" TEXT GENERATED ALWAYS AS (n::text) STORED);
create table "late" ("s" TEXT GENERATED ALWAYS AS (n::text) STORED, "n" NUMERIC, "m" NUMERIC);
create table "odd" ("n" NUMERIC, "m" NUMERIC, "s" TEXT GENERATED ALWAYS AS (odd.n::text) STORED);
create table "parent" ("n" NUMERIC, "m" NUMERIC);
create table "child" ("s" TEXT GENERATED ALWAYS AS (n::text) STORED) INHERITS (parent);
create table "parts" ("k" INTEGER, "n" NUMERIC, "s" TEXT GENERATED ALWAYS AS ('x') STORED) PARTITION BY LIST (k);
create table "plain_parts" ("k" INTEGER, "n" NUMERIC) PARTITION BY LIST (k);
create table "d" ("k" INTEGER, "n" NUMERIC DEFAULT 2.0);
create table "x" ("k" INTEGER PRIMARY KEY, "v" INTEGER);
create table "y" ("k" INTEGER, "k2" INTEGER, "a" INTEGER);
"#;

fn lower(q0: &str, q1: &str) -> Result<Value, FrontendError> {
    lower_with(&format!("{DDL}\n{q0};\n{q1};"), CatalogSource::InferredSeeded)
}

fn lowers(q0: &str, q1: &str) -> Value {
    match lower(q0, q1) {
        Ok(v) => v,
        Err(e) => panic!("expected Ok, got {e}\n{q0}\n{q1}"),
    }
}

/// Refused for a value of type `class` that `reader` reads once it is stored.
fn refused(q0: &str, q1: &str, class: &str, reader: &str) {
    let r = lower(q0, q1);
    let want = format!("a value of type {class} read by {reader} once it is stored in ");
    assert!(
        matches!(&r, Err(FrontendError::Unsupported(m)) if m.contains(&want)),
        "expected a refusal for {class} read by {reader}, got {r:?}\n{q0}\n{q1}"
    );
}

fn collect(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            if m.get("operator").and_then(Value::as_str).is_some_and(|o| o.starts_with("q_exact_")) {
                out.push(v.to_string());
            }
            m.values().for_each(|x| collect(x, out));
        }
        Value::Array(a) => a.iter().for_each(|x| collect(x, out)),
        _ => {}
    }
}

/// The `q_exact_` terms of each side of a lowered pair.
fn exact_terms(v: &Value) -> [Vec<String>; 2] {
    let side = |i: usize| {
        let mut out = Vec::new();
        collect(&v["queries"][i], &mut out);
        out.sort();
        out.dedup();
        out
    };
    [side(0), side(1)]
}

/// The pair lowers, each side stores its value by its spelling, and the two spellings differ.
fn told_apart(q0: &str, q1: &str) {
    let [a, b] = exact_terms(&lowers(q0, q1));
    assert!(!a.is_empty() && !b.is_empty(), "no q_exact term: {a:?} {b:?}\n{q0}\n{q1}");
    assert_ne!(a, b, "{q0}\n{q1}");
}

/// The pair lowers and reads no stored value by its spelling.
fn by_value(q0: &str, q1: &str) {
    let [a, b] = exact_terms(&lowers(q0, q1));
    assert!(a.is_empty() && b.is_empty(), "a q_exact term: {a:?} {b:?}\n{q0}\n{q1}");
}

#[test]
fn a_returning_expression_reads_a_stored_literal_by_its_spelling() {
    // The issue's pairs: A returns '2.0' and B '2.00'.
    told_apart(r#"UPDATE t SET n = 2.0 RETURNING n::text"#, r#"UPDATE t SET n = 2.00 RETURNING n::text"#);
    told_apart(
        r#"INSERT INTO t (id, n) VALUES (1, 2.0) RETURNING n::text"#,
        r#"INSERT INTO t (id, n) VALUES (1, 2.00) RETURNING n::text"#,
    );
    // Under a WHERE the stored value is the THEN of a CASE, and under an alias the item is still
    // an expression.
    told_apart(
        r#"UPDATE t SET n = 2.0 WHERE id = 1 RETURNING n::text AS spelled"#,
        r#"UPDATE t SET n = 2.00 WHERE id = 1 RETURNING n::text AS spelled"#,
    );
    // A float: `-0 = 0`, and they print as '-0' and '0'.
    told_apart(
        r#"UPDATE t SET f = '-0'::float8 RETURNING f::text"#,
        r#"UPDATE t SET f = '0'::float8 RETURNING f::text"#,
    );
    // Any reading counts, also one that happens to be a function of the value: the list is never
    // lowered, so nothing here knows what `+` does.
    told_apart(r#"UPDATE t SET n = 2.0 RETURNING n + 1"#, r#"UPDATE t SET n = 2.00 RETURNING n + 1"#);
}

#[test]
fn a_returning_expression_reads_one_spelling_of_one_parameter() {
    // Both sides store `$1`, one value with one spelling, so the two terms are one term.
    let v = lowers(
        r#"UPDATE t SET n = $1 WHERE id = $2 RETURNING n::text"#,
        r#"UPDATE t SET n = $1 WHERE $2 = id RETURNING n::text"#,
    );
    let [a, b] = exact_terms(&v);
    assert!(!a.is_empty(), "{v}");
    assert_eq!(a, b);
}

#[test]
fn a_returning_expression_does_not_read_a_stored_column_by_its_class() {
    // Over t = {(1, .., 2.0, 2.00, ..)}: A returns '2.0' and B '2.00'.
    refused(
        r#"UPDATE t SET n = n WHERE n = m RETURNING n::text"#,
        r#"UPDATE t SET n = m WHERE n = m RETURNING n::text"#,
        "numeric",
        "a RETURNING expression",
    );
    refused(
        r#"INSERT INTO t (id, n) SELECT id, n FROM t WHERE n = m RETURNING n::text"#,
        r#"INSERT INTO t (id, n) SELECT id, m FROM t WHERE n = m RETURNING n::text"#,
        "numeric",
        "a RETURNING expression",
    );
}

/// The pair is not proved by its values: it is refused, or its two sides store two spellings.
fn not_by_value(q0: &str, q1: &str) {
    if let Ok(v) = lower(q0, q1) {
        let [a, b] = exact_terms(&v);
        assert!(!a.is_empty() && !b.is_empty() && a != b, "lowered by value: {v}\n{q0}\n{q1}");
    }
}

#[test]
fn a_default_the_ddl_states_is_a_stored_value_like_one_written() {
    // d.n defaults to 2.0: A stores the default and returns '2.0', B stores 2.00.
    not_by_value(
        r#"INSERT INTO d (k) VALUES (1) RETURNING n::text"#,
        r#"INSERT INTO d (k, n) VALUES (1, 2.00) RETURNING n::text"#,
    );
    not_by_value(
        r#"INSERT INTO d (k, n) VALUES (1, DEFAULT) RETURNING n::text"#,
        r#"INSERT INTO d (k, n) VALUES (1, 2.00) RETURNING n::text"#,
    );
    // Two lists in two orders.
    not_by_value(
        r#"INSERT INTO d (k, n) VALUES (1, 2.0) RETURNING n::text"#,
        r#"INSERT INTO d (n, k) VALUES (2.00, 1) RETURNING n::text"#,
    );
    // Without the RETURNING expression the default and the value written are one value.
    by_value(r#"INSERT INTO d (k) VALUES (1)"#, r#"INSERT INTO d (k, n) VALUES (1, 2.00)"#);
    by_value(
        r#"INSERT INTO d (k) VALUES (1) RETURNING n"#,
        r#"INSERT INTO d (k, n) VALUES (1, 2.00) RETURNING n"#,
    );
}

#[test]
fn a_returning_item_that_hands_a_column_back_reads_nothing_again() {
    for list in ["n", "t.n", "n AS x", "*", "t.*", "id, n", "upper(s)", "id + 1", "tableoid"] {
        by_value(
            &format!("UPDATE t SET n = 2.0 WHERE id = 1 RETURNING {list}"),
            &format!("UPDATE t SET n = 2.00 WHERE id = 1 RETURNING {list}"),
        );
    }
    // No RETURNING at all, and a DELETE's, which reads rows that were stored before it ran.
    by_value(r#"UPDATE t SET n = 2.0 WHERE id = 1"#, r#"UPDATE t SET n = 2.00 WHERE id = 1"#);
    by_value(
        r#"DELETE FROM t WHERE n = 2.0 RETURNING n::text"#,
        r#"DELETE FROM t WHERE n = 2.00 RETURNING n::text"#,
    );
}

#[test]
fn a_returning_expression_reads_the_columns_it_names_and_every_column_where_that_is_not_known() {
    // The target's own name is its whole row.
    for list in ["row_to_json(t)", "t::text", "(t).n::text", "(SELECT n::text)", "concat(t.*)"] {
        told_apart(
            &format!("UPDATE t SET n = 2.0 WHERE id = 1 RETURNING {list}"),
            &format!("UPDATE t SET n = 2.00 WHERE id = 1 RETURNING {list}"),
        );
    }
    // Under an alias the alias is the name, and a qualified column is that column.
    told_apart(
        r#"UPDATE t AS u SET n = 2.0 WHERE id = 1 RETURNING row_to_json(u)"#,
        r#"UPDATE t AS u SET n = 2.00 WHERE id = 1 RETURNING row_to_json(u)"#,
    );
    told_apart(
        r#"UPDATE t AS u SET n = 2.0 WHERE id = 1 RETURNING u.n::text"#,
        r#"UPDATE t AS u SET n = 2.00 WHERE id = 1 RETURNING u.n::text"#,
    );
    // Of two stored columns, the one the expression names.
    let v = lowers(
        r#"UPDATE t SET n = 2.0, m = 3.0 WHERE id = 1 RETURNING m::text"#,
        r#"UPDATE t SET n = 2.00, m = 3.0 WHERE id = 1 RETURNING m::text"#,
    );
    let [a, b] = exact_terms(&v);
    assert_eq!(a, b, "only m is read again, and both sides spell it 3.0: {v}");
    assert!(a.iter().all(|t| t.contains("3.0")), "{a:?}");
}

#[test]
fn a_numeric_with_a_scale_stores_one_spelling() {
    // numeric(10,2) rounds 2.0 and 2.00 to 2.00, and that is what the list reads.
    by_value(r#"UPDATE t SET n2 = 2.0 RETURNING n2::text"#, r#"UPDATE t SET n2 = 2.00 RETURNING n2::text"#);
    by_value(
        r#"UPDATE t SET n2 = n WHERE n = m RETURNING n2::text"#,
        r#"UPDATE t SET n2 = m WHERE n = m RETURNING n2::text"#,
    );
    // An integer has one spelling to begin with.
    by_value(r#"UPDATE t SET i = 2 RETURNING i::text"#, r#"UPDATE t SET i = 1 + 1 RETURNING i::text"#);
}

#[test]
fn a_generated_column_reads_the_columns_its_expression_names() {
    // The issue's pair: s is '2.0' after A and '2.00' after B.
    told_apart(r#"UPDATE g SET n = 2.0"#, r#"UPDATE g SET n = 2.00"#);
    // A guard is a difference there: over g = {(1, 2.00, ..)} A stores 2.0 and B leaves the row.
    let guard = lowers(
        r#"UPDATE g SET n = 2.0 WHERE k = 1"#,
        r#"UPDATE g SET n = 2.0 WHERE k = 1 AND n IS DISTINCT FROM 2.0"#,
    );
    assert!(!exact_terms(&guard)[0].is_empty(), "{guard}");
    refused(
        r#"UPDATE g SET n = n WHERE n = m"#,
        r#"UPDATE g SET n = m WHERE n = m"#,
        "numeric",
        "the generated column s",
    );
    // A column the expression does not name is stored and compared, as in any table.
    by_value(r#"UPDATE g SET m = 2.0"#, r#"UPDATE g SET m = 2.00"#);
    // The expression may name a column the DDL lists after it.
    told_apart(r#"UPDATE late SET n = 2.0"#, r#"UPDATE late SET n = 2.00"#);
    by_value(r#"UPDATE late SET m = 2.0"#, r#"UPDATE late SET m = 2.00"#);
    // One that names something this does not follow reads every column.
    told_apart(r#"UPDATE odd SET m = 2.0"#, r#"UPDATE odd SET m = 2.00"#);
}

#[test]
fn a_generated_column_the_ddl_does_not_show_reads_every_column() {
    // A table that inherits from the target has columns of its own.
    told_apart(r#"UPDATE parent SET n = 2.0"#, r#"UPDATE parent SET n = 2.00"#);
    refused(
        r#"UPDATE parent SET n = n WHERE n = m"#,
        r#"UPDATE parent SET n = m WHERE n = m"#,
        "numeric",
        "a generated column of a table that inherits from this one, or of a partition of it,",
    );
    told_apart(r#"UPDATE parent SET m = 2.0"#, r#"UPDATE parent SET m = 2.00"#);
    // A partition may compute a generated column by an expression of its own.
    told_apart(r#"UPDATE parts SET n = 2.0"#, r#"UPDATE parts SET n = 2.00"#);
    // A partitioned table with no generated column has none in a partition either.
    by_value(r#"UPDATE plain_parts SET n = 2.0"#, r#"UPDATE plain_parts SET n = 2.00"#);
}

#[test]
fn an_update_from_does_not_return_the_whole_row_of_a_from_relation() {
    // Issue #535. Over y = {(1, 2, 0)}, x = {(1, 10), (2, 20)}: A returns (1,10) and B (2,20).
    let from = "UPDATE ... FROM with a RETURNING item that may read the FROM list";
    for list in ["x", "row_to_json(x)", "x::text", "(x).v"] {
        let r = lower(
            &format!(
                "UPDATE y SET a = 1 FROM x WHERE x.k = y.k AND EXISTS (SELECT 1 FROM x x2 WHERE x2.k = y.k2) RETURNING {list}"
            ),
            &format!(
                "UPDATE y SET a = 1 FROM x WHERE x.k = y.k2 AND EXISTS (SELECT 1 FROM x x2 WHERE x2.k = y.k) RETURNING {list}"
            ),
        );
        assert!(matches!(&r, Err(FrontendError::Unsupported(m)) if m.contains(from)), "{list}: {r:?}");
    }
    // The target's own row and columns are still returned.
    for list in ["y", "y.a", "a", "y.*"] {
        lowers(
            &format!("UPDATE y SET a = 1 FROM x WHERE x.k = y.k RETURNING {list}"),
            &format!("UPDATE y SET a = 1 FROM x WHERE y.k = x.k RETURNING {list}"),
        );
    }
}
