// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! What the frontend finds about the order of a pair's rows (issues #473 and #474).
//!
//! The plan of a query drops the `ORDER BY` it ends in where no `LIMIT`, `OFFSET` or `DISTINCT ON`
//! reads it, so `SELECT a FROM t ORDER BY a` and `SELECT a FROM t ORDER BY a DESC` lower to one
//! plan, and a proof of that plan is of the rows and not of their order. The frontend says so in
//! the plan's `order` field ([`sqleq::Order`]): `same` where it shows both results ordered alike,
//! `unordered` with a reason where it does not, and no field where neither query ends in an
//! `ORDER BY`. Each row of that rule is here, in PostgreSQL and in MySQL, with the spellings of one
//! ordering that are still found the same.

use sqleq::{
    lower_with_dialect, pair_order, pair_orderings, reflexive, reflexive_order, CatalogSource, Dialect, Order, Orderings,
    SortKeys, Unordered,
};

const T: &str = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, b INTEGER, s VARCHAR(20));\n\
                 CREATE TABLE u (id INTEGER PRIMARY KEY, a INTEGER, b INTEGER);";

const SAME: Option<Order> = Some(Order::Same);
const DIFFERS: Option<Order> = Some(Order::Unordered(Unordered::Differs));
const ONE_SIDE: Option<Order> = Some(Order::Unordered(Unordered::OneSide));
const NOT_COMPARED: Option<Order> = Some(Order::Unordered(Unordered::NotCompared));

fn pair(ddl: &str, a: &str, b: &str) -> String {
    format!("{ddl}\n{a};\n{b};")
}

/// The finding the pair's plan carries, which is also what a tool with no plan of it is told
/// ([`pair_order`]), whichever query is written first.
fn found(dialect: Dialect, ddl: &str, a: &str, b: &str) -> Option<Order> {
    let mut out = None;
    for (i, src) in [pair(ddl, a, b), pair(ddl, b, a)].iter().enumerate() {
        let plan = lower_with_dialect(src, CatalogSource::Declared, dialect).unwrap_or_else(|e| panic!("{a}\n{b}\n  refused: {e}"));
        // The field is the finding, and with it the columns each query sorts by.
        let read = Orderings::of_plan(&plan);
        assert_eq!(plan.get("order").cloned(), read.as_ref().map(Orderings::to_json), "the plan's field\n{a}\n{b}");
        assert_eq!(pair_orderings(src, dialect), read, "pair_orderings\n{a}\n{b}");
        let order = Order::of_plan(&plan);
        assert_eq!(read.map(|read| read.order), order, "the finding\n{a}\n{b}");
        assert_eq!(pair_order(src, dialect), order, "pair_order\n{a}\n{b}");
        if i == 1 {
            assert_eq!(order, out, "the finding depends on which query is first\n{a}\n{b}");
        }
        out = order;
    }
    out
}

fn postgres(a: &str, b: &str) -> Option<Order> {
    found(Dialect::Postgres, T, a, b)
}

fn mysql(a: &str, b: &str) -> Option<Order> {
    found(Dialect::MySql, T, a, b)
}

/// Neither query ends in an `ORDER BY`: the plan has no field, as before #474. A subquery's
/// ordering is not the query's.
#[test]
fn a_pair_with_no_final_ordering_has_no_finding() {
    for (a, b) in [
        ("SELECT a FROM t", "SELECT a FROM t WHERE true"),
        ("SELECT a FROM (SELECT a FROM t ORDER BY a) x", "SELECT a FROM (SELECT a FROM t ORDER BY a DESC) x"),
        ("SELECT a FROM t WHERE id IN (SELECT id FROM u ORDER BY a LIMIT 3)", "SELECT a FROM t WHERE id IN (SELECT id FROM u ORDER BY a LIMIT 3)"),
    ] {
        assert_eq!(postgres(a, b), None, "{a}\n{b}");
    }
    assert_eq!(mysql("SELECT a FROM t", "SELECT a FROM t WHERE true"), None);
}

/// One ordering, however each side spells it: by name, by position, by alias, qualified, under a
/// `*`, and with a key that orders nothing after it.
#[test]
fn one_ordering_spelled_two_ways_is_the_same() {
    for (a, b) in [
        ("SELECT a, b FROM t ORDER BY a", "SELECT a, b FROM t ORDER BY 1"),
        ("SELECT a, b FROM t ORDER BY a", "SELECT a, b FROM t ORDER BY t.a"),
        ("SELECT * FROM t ORDER BY a", "SELECT * FROM t ORDER BY 2"),
        ("SELECT a AS x FROM t ORDER BY a", "SELECT a AS x FROM t ORDER BY x"),
        ("SELECT a, b FROM t ORDER BY a ASC", "SELECT a, b FROM t ORDER BY a NULLS LAST"),
        // One value in two columns: either is the key.
        ("SELECT a, a FROM t ORDER BY 1", "SELECT a, a FROM t ORDER BY 2"),
        // Two bodies, one ordering.
        ("SELECT a, b FROM t WHERE a > 0 ORDER BY b DESC, a", "SELECT a, b FROM t WHERE a >= 1 ORDER BY b DESC, a"),
        ("SELECT DISTINCT a FROM t ORDER BY a", "SELECT a FROM t GROUP BY a ORDER BY t.a"),
        ("SELECT a + 1 AS x, b FROM t ORDER BY a + 1", "SELECT a + 1 AS x, b FROM t WHERE true ORDER BY x"),
        ("SELECT s FROM t ORDER BY s", "SELECT s FROM t ORDER BY 1"),
        // `id` is the table's key, so no two rows tie on it and the key after it orders nothing.
        ("SELECT a, id FROM t ORDER BY id, a", "SELECT a, id FROM t ORDER BY id"),
        // A slice reads the ordering, and it is still one.
        ("SELECT a FROM t ORDER BY a LIMIT 5", "SELECT a FROM t WHERE true ORDER BY a LIMIT 5"),
        // A key no returned column holds is one value where it is one expression over one query.
        ("SELECT a FROM t ORDER BY b", "SELECT a FROM t ORDER BY b ASC"),
    ] {
        assert_eq!(postgres(a, b), SAME, "{a}\n{b}");
    }
    for (a, b) in [
        ("SELECT a, b FROM t ORDER BY a", "SELECT a, b FROM t ORDER BY 1"),
        ("SELECT a, b FROM t ORDER BY t.a", "SELECT a, b FROM t ORDER BY a"),
        ("SELECT * FROM t ORDER BY a", "SELECT * FROM t ORDER BY 2"),
        ("SELECT a FROM t ORDER BY a LIMIT 5", "SELECT a FROM t WHERE true ORDER BY a LIMIT 5"),
    ] {
        assert_eq!(mysql(a, b), SAME, "{a}\n{b}");
    }
}

/// The pairs of #473: both queries end in an `ORDER BY`, and the two differ in a key's column,
/// its direction, where it puts NULLs, or the number of keys. Every pair lowers to one plan.
#[test]
fn two_orderings_that_differ_are_unordered() {
    for (a, b) in [
        ("SELECT a FROM t ORDER BY a", "SELECT a FROM t ORDER BY a DESC"),
        ("SELECT a, b FROM t ORDER BY a", "SELECT a, b FROM t ORDER BY b"),
        ("SELECT a FROM t ORDER BY a NULLS FIRST", "SELECT a FROM t ORDER BY a"),
        ("SELECT a, b FROM t ORDER BY a", "SELECT a, b FROM t ORDER BY a, b"),
        ("(SELECT a FROM t ORDER BY a)", "(SELECT a FROM t ORDER BY a DESC)"),
        ("SELECT a FROM t UNION ALL SELECT a FROM u ORDER BY 1", "SELECT a FROM t UNION ALL SELECT a FROM u ORDER BY a DESC"),
        ("SELECT a, count(*) FROM t GROUP BY a ORDER BY a", "SELECT a, count(*) FROM t GROUP BY a ORDER BY 2"),
        // `OFFSET 0` is read as nothing, and the two orderings are still two.
        ("SELECT a FROM t ORDER BY a OFFSET 0", "SELECT a FROM t ORDER BY a DESC OFFSET 0"),
        // One of the two orders nothing (`id = 3` is at most one row): the other still orders.
        ("SELECT a, b FROM t WHERE a = 3 ORDER BY a", "SELECT a, b FROM t WHERE a = 3 ORDER BY b"),
    ] {
        assert_eq!(postgres(a, b), DIFFERS, "{a}\n{b}");
    }
    for (a, b) in [
        ("SELECT a FROM t ORDER BY a", "SELECT a FROM t ORDER BY a DESC"),
        ("SELECT a, b FROM t ORDER BY a", "SELECT a, b FROM t ORDER BY b"),
        ("SELECT a, b FROM t ORDER BY a", "SELECT a, b FROM t ORDER BY a, b"),
    ] {
        assert_eq!(mysql(a, b), DIFFERS, "{a}\n{b}");
    }
}

/// One query ends in an `ORDER BY` and the other in none. The reason is said of the text, so a
/// reader that compares order only where both queries end in one (the benchmark suite) compares
/// none here.
#[test]
fn an_ordering_on_one_side_only_is_unordered() {
    for (a, b) in [
        ("SELECT a FROM t ORDER BY a", "SELECT a FROM t"),
        ("SELECT * FROM t", "SELECT * FROM t ORDER BY 1"),
        ("SELECT a FROM t ORDER BY b", "SELECT a FROM t WHERE true"),
        ("SELECT a, count(*) FROM t GROUP BY a ORDER BY count(*) DESC", "SELECT a, count(*) FROM t GROUP BY a"),
    ] {
        assert_eq!(postgres(a, b), ONE_SIDE, "{a}\n{b}");
    }
    assert_eq!(mysql("SELECT a FROM t ORDER BY a", "SELECT a FROM t"), ONE_SIDE);
    assert_eq!(mysql("SELECT a FROM t", "SELECT a FROM t ORDER BY b DESC"), ONE_SIDE);
}

/// An `ORDER BY` whose every key orders nothing is no ordering: beside a query that ends in none
/// the two results are ordered alike, which is in no order.
#[test]
fn an_ordering_that_orders_nothing_is_none() {
    // `id` is the key, so `id = 3` is at most one row.
    assert_eq!(postgres("SELECT a FROM t WHERE id = 3 ORDER BY id", "SELECT a FROM t WHERE id = 3"), SAME);
    assert_eq!(postgres("SELECT a FROM t WHERE a = 3 ORDER BY a", "SELECT a FROM t WHERE a = 3"), SAME);
    // Both end in one, and neither orders.
    assert_eq!(postgres("SELECT a, b FROM t WHERE a = 3 AND b = 4 ORDER BY a", "SELECT a, b FROM t WHERE a = 3 AND b = 4 ORDER BY b"), SAME);
}

/// One ordering written on both sides is the same ordering, though only one query shows that a key
/// of it orders nothing: the other reads the same rows through a derived table, where the filter
/// and the table's key are out of the frontend's sight.
#[test]
fn one_ordering_is_the_same_whichever_query_shows_a_key_orders_nothing() {
    for (a, b) in [
        // `id` is the key, so `id = 3` is at most one row.
        ("SELECT id, a FROM t WHERE id = 3 ORDER BY a", "SELECT id, a FROM (SELECT id, a FROM t WHERE id = 3) m ORDER BY a"),
        // The filter holds `a` to one value.
        ("SELECT a, b FROM t WHERE a = 3 ORDER BY a, b", "SELECT a, b FROM (SELECT a, b FROM t WHERE a = 3) m ORDER BY a, b"),
        // No two rows tie on `id`.
        ("SELECT id, a FROM t ORDER BY id, a", "SELECT id, a FROM (SELECT id, a FROM t) m ORDER BY id, a"),
    ] {
        assert_eq!(postgres(a, b), SAME, "{a}\n{b}");
        assert_eq!(postgres(b, a), SAME, "{b}\n{a}");
    }
    // Without the key that orders nothing they are one ordering too.
    assert_eq!(
        postgres("SELECT a, b FROM t WHERE a = 3 ORDER BY a, b", "SELECT a, b FROM (SELECT a, b FROM t WHERE a = 3) m ORDER BY b"),
        SAME
    );
    // Another key on the other side is another ordering, as far as the frontend sees.
    assert_eq!(
        postgres("SELECT id, a FROM t WHERE id = 3 ORDER BY a", "SELECT id, a FROM (SELECT id, a FROM t WHERE id = 3) m ORDER BY id"),
        DIFFERS
    );
}

/// Two orderings the frontend does not compare: a key no returned column holds over two bodies, a
/// key it does not read, and a string where a column of the pair declares a collation.
#[test]
fn two_orderings_the_frontend_does_not_compare_are_unordered() {
    for (a, b) in [
        ("SELECT a FROM t ORDER BY b", "SELECT a FROM t WHERE true ORDER BY b"),
        ("SELECT a FROM t ORDER BY b", "SELECT a FROM t WHERE true ORDER BY t.b"),
        ("SELECT a FROM t ORDER BY b LIMIT 5", "SELECT a FROM t WHERE true ORDER BY b LIMIT 5"),
        ("SELECT a FROM t ORDER BY a USING <", "SELECT a FROM t ORDER BY a"),
    ] {
        assert_eq!(postgres(a, b), NOT_COMPARED, "{a}\n{b}");
    }
    // A column that declares a collation: two columns of equal strings may sort in two orders.
    let c = r#"CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, s TEXT COLLATE "C", r TEXT);"#;
    let pg = |a: &str, b: &str| found(Dialect::Postgres, c, a, b);
    assert_eq!(pg("SELECT r FROM t ORDER BY r", "SELECT r FROM t WHERE true ORDER BY 1"), NOT_COMPARED);
    // An integer reads no collation, and one body's column is one column.
    assert_eq!(pg("SELECT a FROM t ORDER BY a", "SELECT a FROM t WHERE true ORDER BY 1"), SAME);
    assert_eq!(pg("SELECT r FROM t ORDER BY r", "SELECT r FROM t ORDER BY 1"), SAME);
}

/// The `ORDER BY` is taken aside and the plan is as it was: two orderings that differ are still
/// one plan, which is why the finding has to be said beside it.
#[test]
fn the_plans_are_as_they_were() {
    let plan = |a: &str, b: &str| lower_with_dialect(&pair(T, a, b), CatalogSource::Declared, Dialect::Postgres).unwrap();
    let differs = plan("SELECT a FROM t ORDER BY a", "SELECT a FROM t ORDER BY a DESC");
    assert_eq!(differs["queries"][0], differs["queries"][1]);
    let plain = plan("SELECT a FROM t", "SELECT a FROM t");
    assert_eq!(differs["queries"], plain["queries"]);
    assert!(plain.get("order").is_none());
    assert_eq!(differs["order"]["sorted"][0], serde_json::json!({"columns": [0], "of": 1}));
    // The field comes with a final ordering alone, so every other plan is byte for byte as before.
    let mut without = differs.clone();
    without.as_object_mut().unwrap().remove("order");
    assert_eq!(without, plain);
}

/// Beside the finding the plan names the returned columns each query sorts by, for a tool that
/// runs the pair and reads the two lists: the keys the ordering leads with that are columns of
/// the result, as positions from 0, and how many columns the result has.
#[test]
fn the_plan_names_the_columns_each_query_sorts_by() {
    let keys = |dialect: Dialect, a: &str, b: &str| -> [Option<Vec<usize>>; 2] {
        let src = pair(T, a, b);
        let plan = lower_with_dialect(&src, CatalogSource::Declared, dialect).unwrap_or_else(|e| panic!("{a}\n{b}\n  refused: {e}"));
        let read = Orderings::of_plan(&plan).unwrap_or_else(|| panic!("no finding\n{a}\n{b}"));
        assert_eq!(pair_orderings(&src, dialect), Some(read.clone()), "{a}\n{b}");
        read.sorted.map(|k| k.map(|k| k.columns))
    };
    let pg = |a: &str, b: &str| keys(Dialect::Postgres, a, b);
    let at = |columns: &[usize]| Some(columns.to_vec());
    for (a, b, want) in [
        // By name, by position, by alias, qualified, and under a `*`.
        ("SELECT a, b FROM t ORDER BY a", "SELECT a, b FROM t ORDER BY 2 DESC, 1", [at(&[0]), at(&[1, 0])]),
        ("SELECT a AS x, b FROM t ORDER BY x", "SELECT a, b FROM t ORDER BY t.b", [at(&[0]), at(&[1])]),
        ("SELECT * FROM t ORDER BY b, id", "SELECT * FROM t ORDER BY s", [at(&[2, 0]), at(&[3])]),
        // A name the select list gives is the output column, whatever column of the table has it.
        ("SELECT b AS a, a AS b FROM t ORDER BY a", "SELECT b, a FROM t ORDER BY a", [at(&[0]), at(&[1])]),
        // One side only.
        ("SELECT a, b FROM t ORDER BY b", "SELECT a, b FROM t", [at(&[1]), None]),
        // The keys up to the first that is no returned column: a list sorted by `a, id` is
        // sorted by `a`, and one sorted by `id` first is read by nothing.
        ("SELECT a, b FROM t ORDER BY a, id, b", "SELECT a, b FROM t ORDER BY id, a", [at(&[0]), None]),
        ("SELECT a, b FROM t ORDER BY a + 1", "SELECT a, b FROM t ORDER BY b", [None, at(&[1])]),
        // A key that orders nothing is one the query sorts by all the same.
        ("SELECT id, a FROM t WHERE a = 3 ORDER BY a, id", "SELECT id, a FROM t WHERE a = 3 ORDER BY id", [at(&[1, 0]), at(&[0])]),
        // Of a set operation, and with a count beside it.
        ("SELECT a FROM t UNION SELECT a FROM u ORDER BY 1", "SELECT a FROM u UNION SELECT a FROM t ORDER BY a DESC", [at(&[0]), at(&[0])]),
        ("SELECT id, a FROM t ORDER BY id LIMIT 3", "SELECT id, a FROM t ORDER BY id DESC LIMIT 3", [at(&[0]), at(&[0])]),
    ] {
        assert_eq!(pg(a, b), want, "{a}\n{b}");
    }
    // The field: the finding as before, and `sorted` beside it.
    let src = pair(T, "SELECT a, b FROM t ORDER BY b", "SELECT a, b FROM t");
    let plan = lower_with_dialect(&src, CatalogSource::Declared, Dialect::Postgres).unwrap();
    let field = serde_json::json!({"finding": "unordered", "reason": "one-side", "sorted": [{"columns": [1], "of": 2}, null]});
    assert_eq!(plan["order"], field);
    assert_eq!(Order::of_plan(&plan), ONE_SIDE, "a reader of the finding alone reads it as before");
    // No `sorted` where neither query sorts by a column it returns first.
    let src = pair(T, "SELECT a FROM t ORDER BY id", "SELECT a FROM t ORDER BY id DESC");
    let plan = lower_with_dialect(&src, CatalogSource::Declared, Dialect::Postgres).unwrap();
    assert!(plan["order"].get("sorted").is_none(), "{}", plan["order"]);
    // A pair with no DDL lowers against a catalog inferred from its own text, whose `t` holds the
    // columns the pair names and no others, in an order of its own. Its `*` is not the table's,
    // so the plan's columns are the plan's alone: the finding is handed on, and no column.
    let undeclared =
        pair("", "SELECT * FROM t WHERE b > 0 ORDER BY b, a", "SELECT * FROM t WHERE b > 0 ORDER BY b DESC, a");
    assert!(lower_with_dialect(&undeclared, CatalogSource::Declared, Dialect::Postgres).is_err());
    let plan = lower_with_dialect(&undeclared, CatalogSource::Inferred, Dialect::Postgres).unwrap();
    assert!(plan["order"].get("sorted").is_some(), "{}", plan["order"]);
    let unread = Orderings { order: Order::Unordered(Unordered::Differs), sorted: [None, None] };
    assert_eq!(pair_orderings(&undeclared, Dialect::Postgres), Some(unread));
    assert_eq!(pair_order(&undeclared, Dialect::Postgres), DIFFERS);
    // Columns that are not of the result are none: a tool reads no list by them.
    let odd = serde_json::json!({"order": {"finding": "same", "sorted": [{"columns": [2], "of": 2}, {"columns": [], "of": 2}]}});
    assert_eq!(Orderings::of_plan(&odd), Some(Orderings { order: Order::Same, sorted: [None, None] }));
    let read = serde_json::json!({"order": {"finding": "same", "sorted": [{"columns": [1, 0], "of": 2}, null]}});
    let want = Orderings { order: Order::Same, sorted: [Some(SortKeys { columns: vec![1, 0], width: 2 }), None] };
    assert_eq!(Orderings::of_plan(&read), Some(want.clone()));
    assert_eq!(want.to_json(), read["order"]);
    // In MySQL a name is the select list's alias first, as there.
    let my = |a: &str, b: &str| keys(Dialect::MySql, a, b);
    assert_eq!(my("SELECT a, b FROM t ORDER BY a", "SELECT a, b FROM t ORDER BY 2 DESC"), [at(&[0]), at(&[1])]);
    assert_eq!(my("SELECT a AS x, b FROM t ORDER BY x", "SELECT a, b FROM t"), [at(&[0]), None]);
}

/// A statement that changes a table returns no list, and has no final ordering.
#[test]
fn a_dml_pair_has_no_finding() {
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, b INTEGER);";
    let delete = "DELETE FROM t WHERE id IN (SELECT id FROM t ORDER BY a LIMIT 3)";
    let plan = lower_with_dialect(&pair(ddl, delete, delete), CatalogSource::Declared, Dialect::Postgres).unwrap();
    assert!(plan.get("order").is_none());
    assert_eq!(pair_order(&pair(ddl, delete, delete), Dialect::Postgres), None);
}

/// A pair the lowering refuses and [`reflexive`] settles has no plan: its finding is read off the
/// two trees, and `sqleq-frontend` prints it beside the reflexive note ([`Order::note`]).
#[test]
fn a_refused_pair_that_is_one_query_says_its_order_too() {
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, j JSONB);";
    // An aggregate the lowering refuses, so the pair is settled as one query.
    let agg = "SELECT jsonb_agg(a) FROM t";
    for (a, b, want) in [
        (format!("{agg} ORDER BY 1"), format!("{agg} ORDER BY 1 DESC"), DIFFERS),
        (format!("{agg} ORDER BY 1"), agg.to_string(), ONE_SIDE),
        (format!("{agg} ORDER BY 1"), format!("{agg} ORDER BY 1"), SAME),
        (agg.to_string(), agg.to_string(), None),
    ] {
        let src = pair(ddl, &a, &b);
        assert!(lower_with_dialect(&src, CatalogSource::Declared, Dialect::Postgres).is_err(), "{a}\n{b}");
        assert!(reflexive(&src), "{a}\n{b}");
        assert_eq!(reflexive_order(&src), want, "{a}\n{b}");
        assert_eq!(pair_order(&src, Dialect::Postgres), want, "pair_order\n{a}\n{b}");
    }
    // The note reads back as the finding, and a pair that is ordered alike has none to print.
    let note = DIFFERS.and_then(Order::note).expect("a note");
    assert_eq!(note, "order: unordered (differs)");
    assert_eq!(Order::of_note(&note), DIFFERS);
    assert_eq!(SAME.and_then(Order::note), None);
}

/// A pair nothing lowers and nothing settles is still told its finding where the text has one, for
/// the fuzzer, which runs the pair whatever the frontend makes of it.
#[test]
fn a_pair_the_frontend_refuses_is_read_off_its_text() {
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, j JSONB);";
    let (a, b) = ("SELECT jsonb_agg(a) FROM t ORDER BY 1", "SELECT jsonb_agg(b) FROM t");
    let src = pair(ddl, a, b);
    assert!(lower_with_dialect(&src, CatalogSource::Declared, Dialect::Postgres).is_err());
    assert!(!reflexive(&src));
    assert_eq!(pair_order(&src, Dialect::Postgres), ONE_SIDE);
    // A pair the reader of its dialect does not take at all is read off its tokens. In MySQL
    // that is every construct off the reader's list, and a key's name is resolved by rules the
    // text alone does not follow: two orderings are not compared, one on one side only is that,
    // and one query is ordered as itself.
    let my = |a: &str, b: &str| pair_order(&pair(T, a, b), Dialect::MySql);
    let refused = "SELECT a, ROW_NUMBER() OVER w FROM t WINDOW w AS (ORDER BY nowhere)";
    assert!(lower_with_dialect(&pair(T, refused, refused), CatalogSource::Declared, Dialect::MySql).is_err());
    assert_eq!(my(&format!("{refused} ORDER BY a"), &format!("{refused} ORDER BY 1")), NOT_COMPARED);
    assert_eq!(my(&format!("{refused} ORDER BY a"), refused), ONE_SIDE);
    assert_eq!(my(&format!("{refused} ORDER BY a"), &format!("{refused} ORDER BY a")), SAME);
    assert_eq!(my(refused, refused), None);
    // And so is text PostgreSQL's parser here does not read.
    let pg = |a: &str, b: &str| pair_order(&pair(T, a, b), Dialect::Postgres);
    let unread = "SELECT a FROM ROWS FROM (generate_series(1, 3)) AS g(a)";
    assert!(matches!(
        lower_with_dialect(&pair(T, unread, unread), CatalogSource::Declared, Dialect::Postgres),
        Err(sqleq::FrontendError::Unsupported(why)) if why.contains("parser does not read")
    ));
    assert_eq!(pg(&format!("{unread} ORDER BY a"), &format!("{unread} ORDER BY a DESC")), NOT_COMPARED);
    assert_eq!(pg(&format!("{unread} ORDER BY a"), unread), ONE_SIDE);
    assert_eq!(pg(unread, unread), None);
}
