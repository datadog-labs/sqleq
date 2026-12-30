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
//! Two more readers are outside the statement and the row: a foreign key that acts when an
//! `UPDATE` changes the key it references (issue #536), and a partition key that is an expression
//! (issue #539). And an `INSERT`'s `ON CONFLICT` clause reads the rows the statement is given.
//!
//! The last test is issue #535: the whole row of an `UPDATE`'s `FROM` relation in `RETURNING`.

use serde_json::Value;
use sqleq::{lower_with, lower_with_ddl, CatalogSource, FrontendError};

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
create table "kp" ("n" NUMERIC PRIMARY KEY, "u" NUMERIC UNIQUE, "m" NUMERIC);
create table "kc" ("n" NUMERIC REFERENCES kp (n) ON UPDATE CASCADE, "s" TEXT GENERATED ALWAYS AS (n::text) STORED);
create table "kq" ("n" NUMERIC PRIMARY KEY, "u" NUMERIC UNIQUE, "m" NUMERIC);
create table "kd" ("n" NUMERIC REFERENCES kq ON UPDATE CASCADE ON DELETE CASCADE);
create table "kr" ("n" NUMERIC PRIMARY KEY, "u" NUMERIC UNIQUE, "m" NUMERIC);
create table "ke" ("a" NUMERIC, FOREIGN KEY (a) REFERENCES kr (u) ON UPDATE CASCADE);
create table "ks" ("n" NUMERIC PRIMARY KEY, "u" NUMERIC UNIQUE, "m" NUMERIC);
create table "kf" ("a" NUMERIC);
ALTER TABLE kf ADD CONSTRAINT kf_a FOREIGN KEY (a) REFERENCES ks (u) ON UPDATE CASCADE;
create table "kt" ("n" NUMERIC PRIMARY KEY, "u" NUMERIC UNIQUE);
create table "kg" ("a" NUMERIC REFERENCES kt (n) ON DELETE CASCADE ON UPDATE SET NULL, "b" NUMERIC REFERENCES kt (u));
create table "kv" ("n" NUMERIC PRIMARY KEY, "u" NUMERIC UNIQUE, "w" NUMERIC UNIQUE, "m" NUMERIC);
create table "kh" ("a" NUMERIC DEFAULT 7 REFERENCES kv (n) ON UPDATE SET DEFAULT,
    "b" NUMERIC REFERENCES kv (u) ON UPDATE RESTRICT ON DELETE SET NULL,
    "c" NUMERIC REFERENCES kv (w) ON UPDATE NO ACTION ON DELETE SET DEFAULT);
create table "fp" ("k" INTEGER, "n" NUMERIC, "m" NUMERIC, PRIMARY KEY (k, n)) PARTITION BY LIST (k);
create table "fp1" PARTITION OF fp FOR VALUES IN (1);
create table "fr" ("k" INTEGER, "a" NUMERIC, FOREIGN KEY (k, a) REFERENCES fp1 (k, n) ON UPDATE SET NULL);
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
fn a_key_a_foreign_key_follows_on_update_is_read_again() {
    // Issue #536. Over kp = {(1, ..)}, kc = {(1, '1')}: A leaves (3.0, '3.0') in kc and B
    // (3.00, '3.00').
    told_apart(r#"UPDATE kp SET n = 3.0 WHERE n = 1"#, r#"UPDATE kp SET n = 3.00 WHERE n = 1"#);
    refused(
        r#"UPDATE kp SET n = u WHERE u = m"#,
        r#"UPDATE kp SET n = m WHERE u = m"#,
        "numeric",
        "a foreign key's action ON UPDATE in another table,",
    );
    // A column the key does not reference is followed nowhere, and an INSERT changes no key.
    by_value(r#"UPDATE kp SET u = 3.0 WHERE n = 1"#, r#"UPDATE kp SET u = 3.00 WHERE n = 1"#);
    by_value(r#"UPDATE kp SET m = 3.0 WHERE n = 1"#, r#"UPDATE kp SET m = 3.00 WHERE n = 1"#);
    by_value(r#"INSERT INTO kp (n) VALUES (3.0)"#, r#"INSERT INTO kp (n) VALUES (3.00)"#);
    // A key that names the table alone references its primary key.
    told_apart(r#"UPDATE kq SET n = 3.0 WHERE n = 1"#, r#"UPDATE kq SET n = 3.00 WHERE n = 1"#);
    by_value(r#"UPDATE kq SET u = 3.0 WHERE n = 1"#, r#"UPDATE kq SET u = 3.00 WHERE n = 1"#);
    // A table constraint, and one a later ALTER TABLE adds, each to a UNIQUE column.
    for parent in ["kr", "ks"] {
        told_apart(
            &format!("UPDATE {parent} SET u = 3.0 WHERE n = 1"),
            &format!("UPDATE {parent} SET u = 3.00 WHERE n = 1"),
        );
        by_value(
            &format!("UPDATE {parent} SET n = 3.0 WHERE n = 1"),
            &format!("UPDATE {parent} SET n = 3.00 WHERE n = 1"),
        );
    }
}

#[test]
fn set_null_and_set_default_act_on_a_key_whose_spelling_changes() {
    // Postgres takes the referenced key to have changed when its bytes have. Over kt = {(3.0, ..)},
    // kg = {(3.0, ..)}: A stores 3.0 over 3.0 and leaves kg alone, B stores 3.00 and nulls kg.a.
    told_apart(r#"UPDATE kt SET n = 3.0 WHERE n = 3"#, r#"UPDATE kt SET n = 3.00 WHERE n = 3"#);
    // So the guard is no longer free: A nulls kg.a over a row that held 3.0, and B leaves the row.
    // Each side stores 3.00 by its spelling, which nothing equates with the value the row held.
    let guarded = lowers(
        r#"UPDATE kt SET n = 3.00 WHERE n = 3"#,
        r#"UPDATE kt SET n = 3.00 WHERE n = 3 AND n IS DISTINCT FROM 3.00"#,
    );
    let [a, b] = exact_terms(&guarded);
    assert!(!a.is_empty() && !b.is_empty(), "{guarded}");
    told_apart(r#"UPDATE kv SET n = 3.0 WHERE n = 3"#, r#"UPDATE kv SET n = 3.00 WHERE n = 3"#);
    // A key with no action on update, or one that only refuses, writes nothing: `kg.b`, and in
    // `kh` RESTRICT and NO ACTION, whatever they do ON DELETE.
    by_value(r#"UPDATE kt SET u = 3.0 WHERE n = 1"#, r#"UPDATE kt SET u = 3.00 WHERE n = 1"#);
    by_value(r#"UPDATE kv SET u = 3.0 WHERE n = 1"#, r#"UPDATE kv SET u = 3.00 WHERE n = 1"#);
    by_value(r#"UPDATE kv SET w = 3.0 WHERE n = 1"#, r#"UPDATE kv SET w = 3.00 WHERE n = 1"#);
    by_value(r#"UPDATE kv SET m = 3.0 WHERE n = 1"#, r#"UPDATE kv SET m = 3.00 WHERE n = 1"#);
}

#[test]
fn a_key_that_references_a_partition_is_followed_from_the_partitioned_table() {
    // `fr` references the partition `fp1`, whose rows an UPDATE of `fp` writes. The key names the
    // columns the two tables share.
    told_apart(r#"UPDATE fp SET n = 3.0 WHERE k = 1"#, r#"UPDATE fp SET n = 3.00 WHERE k = 1"#);
    by_value(r#"UPDATE fp SET m = 3.0 WHERE k = 1"#, r#"UPDATE fp SET m = 3.00 WHERE k = 1"#);
    // A table of no family is not followed from a key on another table's columns of those names.
    by_value(r#"UPDATE kp SET u = 3.0 WHERE n = 1"#, r#"UPDATE kp SET u = 3.00 WHERE n = 1"#);
}

/// The `q_exact_` terms of each side of `src` lowered against `ddl`.
fn exact_terms_under(ddl: &str, src: &str) -> [Vec<String>; 2] {
    match lower_with_ddl(src, ddl, CatalogSource::Declared) {
        Ok(v) => exact_terms(&v),
        Err(e) => panic!("{e}\n{ddl}\n{src}"),
    }
}

#[test]
fn an_action_in_a_statement_that_is_not_read_follows_every_column() {
    // The parser rejects the last statement, so which key it states is not known: any column of
    // any table may be the one it follows.
    let ddl = "CREATE TABLE public.kp (n numeric NOT NULL, m numeric);\n\
               CREATE TABLE public.kc (n numeric);\n\
               ALTER TABLE ONLY public.kc ADD CONSTRAINT kc_n_fkey FOREIGN KEY (n) REFERENCES public.kp(n) \
               on  update\n cascade WITHOUT OVERLAPS PERIOD;";
    let src = "UPDATE kp SET m = 3.0 WHERE n = 1;\nUPDATE kp SET m = 3.00 WHERE n = 1;";
    for action in ["on  update\n cascade", "ON UPDATE SET NULL", "on update set\tdefault"] {
        let [a, b] = exact_terms_under(&ddl.replace("on  update\n cascade", action), src);
        assert!(!a.is_empty() && a != b, "{action}: {a:?} {b:?}");
    }
    // Without the phrase, the same statement follows nothing.
    for action in ["ON DELETE CASCADE", "ON UPDATE RESTRICT ON DELETE SET NULL", "ON UPDATE NO ACTION"] {
        let [a, b] = exact_terms_under(&ddl.replace("on  update\n cascade", action), src);
        assert!(a.is_empty() && b.is_empty(), "{action}: {a:?} {b:?}");
    }
}

#[test]
fn a_partition_key_that_is_an_expression_reads_every_column() {
    // Issue #539. `PARTITION BY LIST ((n::text))` puts 2.0 and 2.00 in two partitions.
    let update = "UPDATE pt SET n = 2.0 WHERE k = 1;\nUPDATE pt SET n = 2.00 WHERE k = 1;";
    let other = "UPDATE pt SET m = 2.0 WHERE k = 1;\nUPDATE pt SET m = 2.00 WHERE k = 1;";
    let insert = "INSERT INTO pt (k, n) VALUES (1, 2.0);\nINSERT INTO pt (k, n) VALUES (1, 2.00);";
    let table = |key: &str| format!("CREATE TABLE pt (k integer, n numeric, m numeric, s text) PARTITION BY {key};");
    for key in ["LIST ((n::text))", "RANGE (k, (n::text))", "LIST (scale(n))", "LIST (s COLLATE \"C\")"] {
        for src in [update, other, insert] {
            let [a, b] = exact_terms_under(&table(key), src);
            assert!(!a.is_empty() && a != b, "{key}: {a:?} {b:?}\n{src}");
        }
    }
    let r = lower_with_ddl(
        "UPDATE pt SET n = n WHERE n = m;\nUPDATE pt SET n = m WHERE n = m;",
        &table("LIST ((n::text))"),
        CatalogSource::Declared,
    );
    let want = "a value of type numeric read by a partition key that is an expression, of the table or of a \
                partition of it, once it is stored in n";
    assert!(matches!(&r, Err(FrontendError::Unsupported(m)) if m.contains(want)), "{r:?}");
    // A key of plain columns puts a row where its values say.
    for key in ["LIST (k)", "RANGE (k, n)", "HASH (n)", "RANGE (n)"] {
        for src in [update, other, insert] {
            let [a, b] = exact_terms_under(&table(key), src);
            assert!(a.is_empty() && b.is_empty(), "{key}: {a:?} {b:?}\n{src}");
        }
    }
    // The key of a partition's own partitions counts, and so does one the parser did not read.
    // A table that is not partitioned has no partition to put a row in.
    let below = "CREATE TABLE pt1 PARTITION OF pt FOR VALUES FROM (0) TO (10) PARTITION BY LIST ((n::text));\n\
                 CREATE TABLE flat (k integer, n numeric, m numeric);";
    let unread = "CREATE TABLE pt2 PARTITION OF pt FOR VALUES FROM (10) TO (20) partition  by LIST (n numeric_ops);\n\
                  CREATE TABLE flat (k integer, n numeric, m numeric);";
    for more in [below, unread] {
        let ddl = format!("{}\n{more}", table("RANGE (k)"));
        let [a, b] = exact_terms_under(&ddl, update);
        assert!(!a.is_empty() && a != b, "{more}: {a:?} {b:?}");
        let [a, b] = exact_terms_under(&ddl, &update.replace("pt", "flat"));
        assert!(a.is_empty() && b.is_empty(), "{more}: {a:?} {b:?}");
    }
}

/// An `ON CONFLICT` clause makes an `INSERT` read the rows it is given, by more than `=`: an
/// index it arbitrates by may be over `(n::text)` or cover the rows where `n::text = '2.0'`, and
/// `DO UPDATE` reads the row as `excluded` and may write over a key a foreign key follows. Each
/// of these pairs leaves two tables on PostgreSQL 17 and 18 under such an index or clause.
#[test]
fn an_insert_under_on_conflict_is_held_to_the_spelling_of_what_it_stores() {
    let reader = "the ON CONFLICT clause, and whatever index it arbitrates by,";
    for clause in [
        "ON CONFLICT DO NOTHING",
        "ON CONFLICT (id) DO NOTHING",
        "ON CONFLICT (id) DO UPDATE SET s = excluded.n::text",
        "ON CONFLICT (id) DO UPDATE SET m = 5 WHERE excluded.n::text = '2.0'",
        "ON CONFLICT (id) DO UPDATE SET n = excluded.n",
    ] {
        // One row, and rows of several, which are numbered.
        told_apart(
            &format!("INSERT INTO t (id, n) VALUES (1, 2.0) {clause}"),
            &format!("INSERT INTO t (id, n) VALUES (1, 2.00) {clause}"),
        );
        told_apart(
            &format!("INSERT INTO t (id, n) VALUES (1, 2.0), (2, 2.0) {clause}"),
            &format!("INSERT INTO t (id, n) VALUES (1, 2.0), (2, 2.00) {clause}"),
        );
        // Under two column lists, and a source that is a SELECT of one row.
        told_apart(
            &format!("INSERT INTO t (id, n) VALUES (1, 2.0) {clause}"),
            &format!("INSERT INTO t (n, id) VALUES (2.00, 1) {clause}"),
        );
        told_apart(
            &format!("INSERT INTO t (id, n) SELECT 1, 2.0 AS n {clause}"),
            &format!("INSERT INTO t (id, n) SELECT 1, 2.00 AS n {clause}"),
        );
        // One parameter is one spelling, and so is one literal.
        for cell in ["$2", "$2::numeric", "2.0", "1.5 + $2"] {
            let [a, b] = exact_terms(&lowers(
                &format!("INSERT INTO t (id, n) VALUES ($1, {cell}) {clause}"),
                &format!("INSERT INTO t (n, id) VALUES ({cell}, $1) {clause}"),
            ));
            assert!(!a.is_empty() && a == b, "{cell} {clause}: {a:?} {b:?}");
        }
        // A value read from a row has no spelling to go by.
        refused(
            &format!("INSERT INTO t (id, n) VALUES (1, (SELECT max(n) FROM d)) {clause}"),
            &format!("INSERT INTO t (n, id) VALUES ((SELECT max(n) FROM d), 1) {clause}"),
            "numeric",
            reader,
        );
        // A `numeric(p, s)` column holds one spelling, and a type whose `=` is identity has one.
        by_value(
            &format!("INSERT INTO t (id, n2) VALUES (1, 2.0) {clause}"),
            &format!("INSERT INTO t (id, n2) VALUES (1, 2.00) {clause}"),
        );
        by_value(
            &format!("INSERT INTO t (id, i) VALUES (1, 2) {clause}"),
            &format!("INSERT INTO t (id, i) VALUES (1, 1 + 1) {clause}"),
        );
    }
    // A value the other side leaves to the column's default is one the statement stores.
    told_apart(
        "INSERT INTO d (k) VALUES (1) ON CONFLICT DO NOTHING",
        "INSERT INTO d (k, n) VALUES (1, 2.00) ON CONFLICT DO NOTHING",
    );
    // Without a clause a row that collides is an error, and the rows are compared by `=`.
    by_value("INSERT INTO t (id, n) VALUES (1, 2.0)", "INSERT INTO t (id, n) VALUES (1, 2.00)");
    by_value("INSERT INTO t (id, n) VALUES (1, 2.0), (2, 2.0)", "INSERT INTO t (id, n) VALUES (1, 2.0), (2, 2.00)");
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
