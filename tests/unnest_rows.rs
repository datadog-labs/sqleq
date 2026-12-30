// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! `unnest` of closed arrays in a `FROM`, read as the relation its rows are.
//!
//! A call over parameters cast to array types is a scan of a table the plan declares for it,
//! keyed by position; a call over `ARRAY[..]` constructors of constants is the `VALUES` list of
//! its rows. These pin what the frontend writes for each, the names Postgres gives the rows, and
//! what stays refused, where `= ANY` over a parameter's array is read as membership in the
//! call's rows, and where a call that is an item of a select list is read as the call in that
//! `SELECT`'s `FROM`; they run no prover. The pairs in `tests/pairs/unnest/` run every axis.

use serde_json::Value;
use sqleq::{lower_with, lower_with_dialect, CatalogSource, Dialect, FrontendError};

const T: &str = "CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text, tags integer[]);";

fn pair(a: &str, b: &str) -> String {
    format!("{T}\n{a};\n{b};")
}

fn plan(a: &str, b: &str) -> Value {
    match lower_with(&pair(a, b), CatalogSource::InferredSeeded) {
        Ok(v) => v,
        Err(e) => panic!("expected the pair to lower, got {e}\n  {a}\n  {b}"),
    }
}

/// The two queries of the plan of `q` against itself are one, so this is `q`'s.
fn query(q: &str) -> Value {
    plan(q, q)["queries"][0].clone()
}

/// The refusal of `q` against itself, which is `unsupported`.
fn refusal(q: &str) -> String {
    match lower_with(&pair(q, q), CatalogSource::InferredSeeded) {
        Err(FrontendError::Unsupported(m)) => m,
        Err(e) => panic!("expected an unsupported refusal, got {e}\n  {q}"),
        Ok(_) => panic!("expected a refusal, but it lowered\n  {q}"),
    }
}

/// The tables the plan declares for arrays' rows: every schema but `t`'s.
fn declared(v: &Value) -> Vec<&Value> {
    v["schemas"].as_array().expect("schemas").iter().filter(|s| s["name"] != "t").collect()
}

#[test]
fn a_call_over_parameters_is_a_scan_of_a_table_the_plan_declares() {
    let v = plan(
        "SELECT x FROM unnest($1::integer[]) AS u (x)",
        "SELECT x FROM unnest(CAST($1 AS int[])) AS u (x)",
    );
    // One table for the two spellings of the call, and one plan.
    let tables = declared(&v);
    assert_eq!(tables.len(), 1, "{:#}", v["schemas"]);
    assert_eq!(v["queries"][0], v["queries"][1]);
    let t = tables[0];
    // No statement can name it.
    assert!(t["name"].as_str().is_some_and(|n| n.starts_with("__sqleq_rows_")), "{t:#}");
    // A position that is the key and is never NULL, then the elements, which may be.
    assert_eq!(t["key"], serde_json::json!([[0]]));
    assert_eq!(t["nullable"], serde_json::json!([false, true]));
    assert_eq!(t["types"], serde_json::json!(["INTEGER", "INTEGER"]));
    // The plan does not hold the rows to the array: no number of rows escapes that.
    let left_out = t["left_out"].as_array().expect("left_out");
    assert_eq!(left_out.len(), 1, "{t:#}");
    assert_eq!(left_out[0]["rows"], 0);
    assert!(left_out[0]["what"].as_str().is_some_and(|w| w.contains("unnest($1::int4[])")), "{t:#}");
    // The parameter is in the table and nowhere else in the plan.
    assert!(!v["queries"].to_string().contains("QP1"), "{:#}", v["queries"]);
}

#[test]
fn another_call_is_another_table() {
    for (a, b) in [
        // Another parameter, another element type, another number of arrays, a modifier.
        ("SELECT x FROM unnest($1::integer[]) AS u (x)", "SELECT x FROM unnest($2::integer[]) AS u (x)"),
        ("SELECT count(*) FROM unnest($1::integer[]) AS u (x)", "SELECT count(*) FROM unnest($1::bigint[]) AS u (x)"),
        ("SELECT count(*) FROM unnest($1::varchar[]) AS u (x)", "SELECT count(*) FROM unnest($1::varchar(3)[]) AS u (x)"),
    ] {
        let v = match lower_with(&pair(a, b), CatalogSource::InferredSeeded) {
            Ok(v) => v,
            // Two parameter lists are refused for that, which is not this test's subject.
            Err(FrontendError::ParameterMisaligned(_)) => continue,
            Err(e) => panic!("{e}\n  {a}\n  {b}"),
        };
        assert_eq!(declared(&v).len(), 2, "{a}\n{b}\n{:#}", v["schemas"]);
        assert_ne!(v["queries"][0], v["queries"][1], "{a}\n{b}");
    }
    // The arrays of one call zip, so the call is one table and not one for each array.
    let v = plan(
        "SELECT x, y FROM unnest($1::integer[], $2::text[]) AS u (x, y)",
        "SELECT x, y FROM unnest($1::integer[], $2::text[]) AS u (x, y)",
    );
    let tables = declared(&v);
    assert_eq!(tables.len(), 1);
    assert_eq!(tables[0]["types"], serde_json::json!(["INTEGER", "INTEGER", "VARCHAR"]));
    assert_eq!(tables[0]["nullable"], serde_json::json!([false, true, true]));
}

/// What a schema says of its column `j`: its type, whether it may be `NULL`, and its limits.
fn column(schema: &Value, j: usize) -> (Value, Value, Vec<Value>) {
    let limits = schema["limits"].as_array().map(|l| {
        l.iter()
            .filter(|limit| limit["column"] == j)
            .map(|limit| {
                let mut limit = limit.clone();
                limit.as_object_mut().expect("a limit").remove("column");
                limit
            })
            .collect()
    });
    (schema["types"][j].clone(), schema["nullable"][j].clone(), limits.unwrap_or_default())
}

#[test]
fn an_element_is_typed_as_a_column_of_its_type_is() {
    let call = |ty: &str| format!("SELECT x FROM unnest($1::{ty}[]) AS u (x)");
    for (ty, other) in [
        ("integer", "int4"),
        ("int", "pg_catalog.int4"),
        ("bigint", "int8"),
        ("smallint", "INT2"),
        ("boolean", "bool"),
        ("real", "float4"),
        ("double precision", "float8"),
        ("numeric", "decimal"),
        ("character varying", "varchar"),
        ("timestamp without time zone", "timestamp"),
        ("timestamp with time zone", "timestamptz"),
        ("time without time zone", "time"),
        ("time with time zone", "timetz"),
        ("text", "pg_catalog.text"),
        ("uuid", "UUID"),
        ("date", "pg_catalog.date"),
        ("jsonb", "JSONB"),
        ("bytea", "pg_catalog.bytea"),
        ("interval", "INTERVAL"),
        // A modifier is part of the type, and is one text however it is spaced or cased.
        ("varchar(3)", "VARCHAR (3)"),
        ("numeric(10, 2)", "NUMERIC(10,2)"),
        ("char", "CHAR"),
    ] {
        // One table for the two spellings, and the same one whichever side declares it.
        let ab = plan(&call(ty), &call(other));
        let ba = plan(&call(other), &call(ty));
        assert_eq!(declared(&ab).len(), 1, "{ty} and {other}: {:#}", ab["schemas"]);
        assert_eq!(ab["queries"][0], ab["queries"][1], "{ty} and {other}");
        assert_eq!(ab["schemas"], ba["schemas"], "{ty} and {other}");
        // Its element is what a nullable column declared with the type is.
        let src = format!("CREATE TABLE s (k bigint PRIMARY KEY, c {ty});\nSELECT c FROM s;\nSELECT c FROM s;");
        let s = lower_with(&src, CatalogSource::InferredSeeded).unwrap_or_else(|e| panic!("{ty}: {e}"));
        assert_eq!(column(declared(&ab)[0], 1), column(&s["schemas"][0], 1), "{ty}");
        assert_eq!(column(declared(&ab)[0], 0), column(&s["schemas"][0], 0), "the position, beside {ty}");
    }
}

#[test]
fn a_call_over_constructors_is_the_values_list_of_its_rows() {
    // Row by row, a shorter array padded with NULL, and the position where it is asked for.
    for (call, rows) in [
        ("unnest(ARRAY[1, 2], ARRAY['x', 'y']) AS u (x, y)", "(VALUES (1, 'x'), (2, 'y')) AS u (x, y)"),
        ("unnest(ARRAY[1], ARRAY['x', 'y']) AS u (x, y)", "(VALUES (1, 'x'), (NULL, 'y')) AS u (x, y)"),
        (
            "unnest(ARRAY[7, 8]) WITH ORDINALITY AS u (x, y)",
            "(VALUES (7, CAST(1 AS bigint)), (8, CAST(2 AS bigint))) AS u (x, y)",
        ),
        // A cast around the constructor converts each element.
        ("unnest(ARRAY[1, 2]::text[], ARRAY[3, 4]) AS u (x, y)", "(VALUES (CAST(1 AS text), 3), (CAST(2 AS text), 4)) AS u (x, y)"),
        // A parameter is an element like any other.
        ("unnest(ARRAY[1, $1], ARRAY[$2, 'k']) AS u (x, y)", "(VALUES (1, $2), ($1, 'k')) AS u (x, y)"),
    ] {
        let v = plan(&format!("SELECT x, y FROM {call}"), &format!("SELECT x, y FROM {rows}"));
        assert_eq!(v["queries"][0], v["queries"][1], "{call}");
        assert!(declared(&v).is_empty(), "{call}: {:#}", v["schemas"]);
    }
}

#[test]
fn the_rows_and_their_columns_go_by_the_names_postgres_gives_them() {
    let one = "unnest($1::integer[])";
    let scan = query(&format!("SELECT x FROM {one} AS u (x)"));
    // One array: the column is `unnest`, or the alias; so is the relation.
    for q in [
        format!("SELECT unnest FROM {one}"),
        format!("SELECT unnest.unnest FROM {one}"),
        format!("SELECT u FROM {one} AS u"),
        format!("SELECT u.u FROM {one} AS u"),
        format!("SELECT \"U\".\"U\" FROM {one} AS \"U\""),
        // `LATERAL` before a call that names no column says nothing.
        format!("SELECT x FROM LATERAL {one} AS u (x)"),
    ] {
        assert_eq!(query(&q), scan, "{q}");
    }
    // The position is `ordinality`, after the call's columns, and an alias's list may name it.
    let both = query(&format!("SELECT x, n FROM {one} WITH ORDINALITY AS u (x, n)"));
    for q in [
        format!("SELECT unnest, ordinality FROM {one} WITH ORDINALITY"),
        format!("SELECT u.u, u.ordinality FROM {one} WITH ORDINALITY AS u"),
        format!("SELECT u.x, u.ordinality FROM {one} WITH ORDINALITY AS u (x)"),
    ] {
        assert_eq!(query(&q), both, "{q}");
    }
    // Several arrays: a column the alias does not name is `unnest`, which names it while it is
    // the only one. Two of them are a name Postgres calls ambiguous, and so are no column here.
    let two = "unnest($1::integer[], $2::text[])";
    assert_eq!(
        query(&format!("SELECT u.a, u.unnest FROM {two} AS u (a)")),
        query(&format!("SELECT u.a, u.b FROM {two} AS u (a, b)")),
    );
    assert_eq!(query(&format!("SELECT * FROM {two}")), query(&format!("SELECT * FROM {two} AS u (a, b)")));
    for q in [format!("SELECT unnest FROM {two}"), format!("SELECT u FROM {two} AS u")] {
        // Read as the whole row, which is refused: no column answers to the name.
        assert!(refusal(&q).contains("whole-row reference"), "{q}");
    }
    // What Postgres rejects in an alias.
    assert!(refusal(&format!("SELECT a FROM {one} AS u (a, b, c)")).contains("an alias that names 3 columns of 1"));
    assert!(refusal(&format!("SELECT a FROM {one} AS u (a integer)")).contains("an alias that declares a column's type"));
}

#[test]
fn a_call_the_rewrite_does_not_read_stays_refused() {
    const UNREAD: &str = "unnest in a FROM, which is read only over parameters cast to arrays of a predefined type";
    for q in [
        // An array that names a column is another array for each row.
        "SELECT x FROM t, unnest(t.tags) AS u (x)",
        // Neither known rows nor one parameter's.
        "SELECT x FROM unnest(ARRAY[1, $1]::integer[], $2::text[]) AS u (x, y)",
        // Other spellings of an array.
        "SELECT x FROM unnest('{1,2}'::integer[]) AS u (x)",
        "SELECT x FROM unnest(array_append($1::integer[], 1)) AS u (x)",
        "SELECT x FROM unnest(ARRAY[ARRAY[1, 2], ARRAY[3, 4]]) AS u (x)",
        "SELECT x FROM unnest($1::integer[][]) AS u (x)",
        // A parameter nothing types.
        "SELECT x FROM unnest($1) AS u (x)",
        // A type the DDL may declare: a name Postgres does not predefine, a name through a schema
        // that is not `pg_catalog`, and a quoted name.
        "SELECT x FROM unnest($1::mood[]) AS u (x)",
        "SELECT x FROM unnest($1::public.point[]) AS u (x)",
        "SELECT x FROM unnest($1::\"int4\"[]) AS u (x)",
    ] {
        let m = refusal(q);
        assert!(m.contains(UNREAD), "{q}: {m}");
    }
    // Through `pg_catalog` a name can be another type than the bare one: `pg_catalog.char` is the
    // one-byte `"char"`. So a type with a modifier, or a name that stands for one, is read bare.
    for q in [
        "SELECT x FROM unnest($1::pg_catalog.char[]) AS u (x)",
        "SELECT x FROM unnest($1::pg_catalog.varchar(3)[]) AS u (x)",
    ] {
        let m = refusal(q);
        assert!(m.contains(UNREAD), "{q}: {m}");
    }
}

#[test]
fn the_parameters_of_a_call_are_still_the_statements() {
    // The two sides take two parameter lists, which is refused as it was, though the plan of
    // either side names no parameter.
    let a = "SELECT x FROM unnest($1::integer[], $2::text[]) AS u (x, y)";
    let b = "SELECT x FROM unnest($1::integer[]) AS u (x)";
    match lower_with(&pair(a, b), CatalogSource::InferredSeeded) {
        Err(FrontendError::ParameterMisaligned(m)) => assert!(m.starts_with("arity:"), "{m}"),
        other => panic!("expected a parameter-misaligned refusal, got {other:?}"),
    }
}

#[test]
fn a_call_in_a_delete_or_an_update_is_read_where_the_statement_is() {
    let v = plan(
        "DELETE FROM t WHERE id IN (SELECT * FROM unnest($1::bigint[]))",
        "DELETE FROM t WHERE id IN (SELECT x FROM unnest($1::bigint[]) AS u (x))",
    );
    assert_eq!(declared(&v).len(), 1);
    let v = plan(
        "UPDATE t SET b = 'k' FROM unnest($1::bigint[]) AS u (x) WHERE t.id = u.x",
        "UPDATE t SET b = 'k' WHERE t.id IN (SELECT x FROM unnest($1::bigint[]) AS u (x))",
    );
    assert_eq!(declared(&v).len(), 1);
}

/// Whether query `side` of the plan reads parameter `n` itself, and not only a table of its rows.
fn reads(v: &Value, side: usize, n: u32) -> bool {
    v["queries"][side].to_string().contains(&format!("QP{n}"))
}

const IN_ROWS: &str = "SELECT id FROM t WHERE a IN (SELECT * FROM unnest($1::integer[]))";

#[test]
fn membership_in_the_array_is_membership_in_its_rows_where_only_true_is_read() {
    // `= ANY` over the array against `IN` over the call's rows: one plan, which names no
    // parameter, in each position that reads only whether the test is TRUE.
    for (a, b) in [
        // A filter, through AND, OR and parentheses, under either spelling of the quantifier.
        ("SELECT id FROM t WHERE a = ANY($1::integer[])", IN_ROWS),
        (
            "SELECT id FROM t WHERE (a = SOME(CAST($1 AS int4[])) OR b = 'x') AND id > 0",
            "SELECT id FROM t WHERE (a IN (SELECT * FROM unnest($1::int[])) OR b = 'x') AND id > 0",
        ),
        // A join's ON, an outer join's too, and a HAVING.
        (
            "SELECT t.id, s.id FROM t LEFT JOIN t AS s ON s.a = t.a AND s.id = ANY($1::bigint[])",
            "SELECT t.id, s.id FROM t LEFT JOIN t AS s ON s.a = t.a AND s.id IN (SELECT * FROM unnest($1::bigint[]))",
        ),
        (
            "SELECT a FROM t GROUP BY a HAVING a = ANY($1::integer[])",
            "SELECT a FROM t GROUP BY a HAVING a IN (SELECT * FROM unnest($1::integer[]))",
        ),
        // The filter of a subquery, wherever the subquery stands.
        (
            "SELECT id FROM t WHERE NOT EXISTS (SELECT 1 FROM t AS s WHERE s.id = t.id AND s.a = ANY($1::integer[]))",
            "SELECT id FROM t WHERE NOT EXISTS \
             (SELECT 1 FROM t AS s WHERE s.id = t.id AND s.a IN (SELECT * FROM unnest($1::integer[])))",
        ),
        // A DELETE, and an UPDATE, whose WHERE is the condition of a WHEN by then.
        ("DELETE FROM t WHERE id = ANY($1::bigint[])", "DELETE FROM t WHERE id IN (SELECT * FROM unnest($1::bigint[]))"),
        (
            "UPDATE t SET b = 'k' WHERE id = ANY($1::bigint[]) RETURNING id",
            "UPDATE t SET b = 'k' WHERE id IN (SELECT * FROM unnest($1::bigint[])) RETURNING id",
        ),
        // The condition of a WHEN and an aggregate's FILTER, wherever they stand.
        (
            "SELECT CASE WHEN a = ANY($1::integer[]) THEN 1 ELSE 0 END FROM t",
            "SELECT CASE WHEN a IN (SELECT * FROM unnest($1::integer[])) THEN 1 ELSE 0 END FROM t",
        ),
        (
            "SELECT count(*) FILTER (WHERE a = ANY($1::integer[])) FROM t",
            "SELECT count(*) FILTER (WHERE a IN (SELECT * FROM unnest($1::integer[]))) FROM t",
        ),
        // `IN (SELECT unnest(A))` is read as `= ANY(A)` in these positions, so it is this test.
        ("SELECT id FROM t WHERE a IN (SELECT unnest($1::integer[]))", IN_ROWS),
    ] {
        let v = plan(a, b);
        assert_eq!(v["queries"][0], v["queries"][1], "{a}\n{b}");
        assert_eq!(declared(&v).len(), 1, "{a}\n{b}");
        assert!(!reads(&v, 0, 1), "{a}");
    }
}

#[test]
fn membership_in_the_array_stays_the_arrays_wherever_else() {
    let unread = |a: &str, b: &str| {
        let v = plan(a, b);
        assert!(reads(&v, 0, 1), "{a}");
        assert_ne!(v["queries"][0], v["queries"][1], "{a}\n{b}");
    };
    // Where the value of the test is read, a NULL array shows: NULL from the first, which has
    // no rows for the second, and FALSE from that.
    unread("SELECT t.a = ANY($1::integer[]) FROM t", "SELECT t.a IN (SELECT * FROM unnest($1::integer[])) FROM t");
    unread(
        "SELECT id FROM t WHERE NOT (a = ANY($1::integer[]))",
        "SELECT id FROM t WHERE a NOT IN (SELECT * FROM unnest($1::integer[]))",
    );
    unread("SELECT id FROM t WHERE a <> ALL($1::integer[])", "SELECT id FROM t WHERE a NOT IN (SELECT * FROM unnest($1::integer[]))");
    unread(
        "SELECT id FROM t WHERE (a = ANY($1::integer[])) IS NULL",
        "SELECT id FROM t WHERE (a IN (SELECT * FROM unnest($1::integer[]))) IS NULL",
    );
    unread(
        "SELECT CASE WHEN id > 0 THEN a = ANY($1::integer[]) END FROM t",
        "SELECT CASE WHEN id > 0 THEN a IN (SELECT * FROM unnest($1::integer[])) END FROM t",
    );
    // The pair has another table than this array's: of another element type, of a type with a
    // modifier, of a call over two arrays. And a parameter under no cast states no element type.
    unread("SELECT id FROM t WHERE a = ANY($1::bigint[])", IN_ROWS);
    unread(
        "SELECT id FROM t WHERE b = ANY($1::varchar(3)[])",
        "SELECT id FROM t WHERE b IN (SELECT * FROM unnest($1::varchar[]))",
    );
    unread(
        "SELECT id FROM t WHERE a = ANY($1::integer[]) AND $2::text[] IS NOT NULL",
        "SELECT id FROM t WHERE a IN (SELECT x FROM unnest($1::integer[], $2::text[]) AS u (x, y))",
    );
    unread("SELECT id FROM t WHERE a = ANY($1)", IN_ROWS);
    // And a pair no FROM of which calls `unnest` has no table: the test is the array's.
    let q = "SELECT id FROM t WHERE a = ANY($1::integer[])";
    let v = plan(q, q);
    assert!(declared(&v).is_empty(), "{:#}", v["schemas"]);
    assert!(reads(&v, 0, 1));
}

#[test]
fn a_call_that_is_an_item_of_a_select_list_is_the_call_in_its_from() {
    // The list's form against the `FROM`'s: one plan.
    for (listed, from) in [
        // Each row of the `SELECT` once for each row of the call, under the name the item had.
        (
            "SELECT id, unnest($1::integer[]) AS x FROM t WHERE a > 0",
            "SELECT t.id, u.x FROM t, unnest($1::integer[]) AS u (x) WHERE t.a > 0",
        ),
        ("SELECT id, (unnest($1::integer[])) FROM t", "SELECT t.id, u.x AS unnest FROM t, unnest($1::integer[]) AS u (x)"),
        // The calls of one list are one call over all their arrays: side by side, by position.
        (
            "SELECT unnest($1::integer[]) AS x, id, unnest($2::text[]) AS y FROM t",
            "SELECT u.x, t.id, u.y FROM t, unnest($1::integer[], $2::text[]) AS u (x, y)",
        ),
        // `DISTINCT`, `ORDER BY` and `LIMIT` read the rows the calls have returned.
        (
            "SELECT DISTINCT unnest($1::integer[]) AS x FROM t",
            "SELECT DISTINCT u.x FROM t, unnest($1::integer[]) AS u (x)",
        ),
        (
            "SELECT id, unnest($1::integer[]) AS x FROM t ORDER BY id, x LIMIT 3",
            "SELECT t.id, u.x FROM t, unnest($1::integer[]) AS u (x) ORDER BY t.id, u.x LIMIT 3",
        ),
        // In parentheses as out of them, the keys after them being the `SELECT`'s own.
        (
            "(SELECT id, unnest($1::integer[]) AS x FROM t) ORDER BY id, x LIMIT 3",
            "SELECT t.id, u.x FROM t, unnest($1::integer[]) AS u (x) ORDER BY t.id, u.x LIMIT 3",
        ),
        // In each `SELECT` of a query by itself: a branch of a set operation, a derived table, a
        // subquery of an expression.
        (
            "SELECT a FROM t UNION ALL SELECT unnest($1::integer[])",
            "SELECT a FROM t UNION ALL SELECT x FROM unnest($1::integer[]) AS u (x)",
        ),
        (
            "SELECT s.k FROM (SELECT unnest($1::integer[]) AS k) AS s JOIN t ON t.a = s.k",
            "SELECT s.k FROM (SELECT x AS k FROM unnest($1::integer[]) AS u (x)) AS s JOIN t ON t.a = s.k",
        ),
        (
            "SELECT id, (SELECT unnest($1::integer[]) LIMIT 1) FROM t",
            "SELECT id, (SELECT x FROM unnest($1::integer[]) AS u (x) LIMIT 1) FROM t",
        ),
        // Over constructors the rows are known.
        ("SELECT id, unnest(ARRAY[1, 2]) AS x FROM t", "SELECT t.id, u.x FROM t, unnest(ARRAY[1, 2]) AS u (x)"),
        // The source of an `INSERT` is a query like another.
        (
            "INSERT INTO t (id, a) SELECT unnest($1::bigint[]), unnest($2::integer[])",
            "INSERT INTO t (id, a) SELECT u.x, u.y FROM unnest($1::bigint[], $2::integer[]) AS u (x, y)",
        ),
    ] {
        let v = plan(listed, from);
        assert_eq!(v["queries"][0], v["queries"][1], "{listed}\n{from}");
        assert!(!v["queries"].to_string().to_lowercase().contains("unnest"), "{listed}: {:#}", v["queries"]);
    }
    // The table is the one the `FROM`'s form declares, and the parameter is in it and nowhere else.
    let v = plan("SELECT id, unnest($1::integer[]) FROM t", "SELECT id, unnest(CAST($1 AS int4[])) FROM t");
    assert_eq!(declared(&v).len(), 1, "{:#}", v["schemas"]);
    assert!(!reads(&v, 0, 1) && !reads(&v, 1, 1), "{:#}", v["queries"]);
}

#[test]
fn a_call_in_a_select_list_stays_refused_where_it_is_not_the_call_in_the_from() {
    const SCALAR: &str = "set-returning function UNNEST in scalar position";
    for q in [
        // Postgres groups and aggregates first and expands the calls after: a product in the
        // `FROM` would be grouped and counted with the rows.
        "SELECT count(*), unnest($1::integer[]) FROM t",
        "SELECT a, unnest($1::integer[]) FROM t GROUP BY a",
        "SELECT unnest($1::integer[]) FROM t HAVING true",
        "SELECT unnest($1::integer[]) AS x FROM t ORDER BY count(*)",
        // The `ORDER BY` after the parentheses of a `SELECT` is that `SELECT`'s own, and a window
        // function in a key is computed before the calls are expanded, as an aggregate is.
        "(SELECT unnest($1::integer[]) AS x FROM t) ORDER BY count(*)",
        "((SELECT unnest($1::integer[]) AS x FROM t)) ORDER BY count(*) OVER ()",
        "SELECT unnest($1::integer[]) AS x FROM t ORDER BY count(*) OVER ()",
        // `DISTINCT ON` picks among the rows the calls return.
        "SELECT DISTINCT ON (a) a, unnest($1::integer[]) FROM t",
        // An aggregate under a subquery can be this `SELECT`'s, so any is taken for one.
        "SELECT a, unnest($1::integer[]) FROM t WHERE a > (SELECT max(a) FROM t)",
        // A bare `*` would read the call's columns with the `FROM`'s.
        "SELECT *, unnest($1::integer[]) FROM t",
        // A call that is not an item by itself, or is in no list.
        "SELECT unnest($1::integer[]) + 1 FROM t",
        "SELECT coalesce(unnest($1::integer[]), 0) FROM t",
        "SELECT a FROM t ORDER BY unnest($1::integer[])",
        // An array the rewrite does not read, alone or beside one it does; the two kinds of
        // array in one list.
        "SELECT unnest(tags) FROM t",
        "SELECT unnest($1::integer[]), unnest(tags) FROM t",
        "SELECT unnest($1::integer[][]) FROM t",
        "SELECT unnest($1::integer[]), unnest(ARRAY[1, 2]) FROM t",
        // A statement's own lists are no query's, and Postgres accepts no such call in one.
        "DELETE FROM t WHERE id = $1 RETURNING unnest($2::integer[])",
        "UPDATE t SET a = $1 WHERE id = $2 RETURNING unnest($3::integer[])",
        "INSERT INTO t (id, a) SELECT $1::bigint, $2::integer RETURNING unnest($3::integer[])",
        "UPDATE t SET a = unnest($1::integer[])",
        "UPDATE t SET a = unnest($1::integer[]) WHERE id = $2",
    ] {
        let m = refusal(q);
        assert!(m.contains(SCALAR), "{q}: {m}");
    }
    // Another set-returning function is no array's rows.
    assert!(refusal("SELECT generate_series(1, 3)").contains("set-returning function GENERATE_SERIES"));
    // A query within such a list is a query: the call in its list is read.
    let v = plan(
        "UPDATE t SET a = (SELECT unnest($1::integer[]) LIMIT 1) WHERE id = $2",
        "UPDATE t SET a = (SELECT x FROM unnest($1::integer[]) AS u (x) LIMIT 1) WHERE id = $2",
    );
    assert_eq!(declared(&v).len(), 1, "{:#}", v["schemas"]);
}

#[test]
fn only_postgres_and_only_where_the_declared_catalog_is_lowered_against() {
    let q = "SELECT x FROM unnest(ARRAY[1, 2]) AS u (x)";
    // The catalog inferred from the queries alone declares nothing, so nothing is declared for
    // an array either, and a constructor's rows are not written.
    for call in ["unnest($1::integer[]) AS u (x)", "unnest(ARRAY[1, 2]) AS u (x)"] {
        let over = format!("SELECT t.id FROM t JOIN {call} ON u.x = t.a");
        match lower_with(&format!("{over};\n{over};"), CatalogSource::Inferred) {
            Err(FrontendError::Unsupported(m)) => assert!(m.contains("against a declared catalog"), "{call}: {m}"),
            other => panic!("expected an unsupported refusal, got {other:?}\n  {call}"),
        }
    }
    // MySQL and SQLite have no such call.
    for dialect in [Dialect::MySql, Dialect::Sqlite] {
        for q in [q, "SELECT id, unnest(ARRAY[1, 2]) FROM t"] {
            let src = format!("CREATE TABLE t (id integer PRIMARY KEY, a integer);\n{q};\n{q};");
            assert!(lower_with_dialect(&src, CatalogSource::Declared, dialect).is_err(), "{dialect:?}: {q}");
        }
    }
    // A call in a select list is read where a call in a `FROM` is.
    let listed = "SELECT id, unnest($1::integer[]) FROM t";
    match lower_with(&format!("{listed};\n{listed};"), CatalogSource::Inferred) {
        Err(FrontendError::Unsupported(m)) => assert!(m.contains("set-returning function"), "{m}"),
        other => panic!("expected an unsupported refusal, got {other:?}"),
    }
    // Under the declared catalog a constructor's rows are read as under the seeded one.
    assert!(lower_with(&pair(q, q), CatalogSource::Declared).is_ok());
}
