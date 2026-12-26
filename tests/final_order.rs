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
const KEYS: Option<Order> = Some(Order::Keys);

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

/// Two orderings the frontend does not compare: a key it does not read, a key no returned column
/// holds that the select list cannot take or that is of another type than the key it is paired
/// with, and a string where a column of the pair declares a collation.
#[test]
fn two_orderings_the_frontend_does_not_compare_are_unordered() {
    for (a, b) in [
        ("SELECT a FROM t ORDER BY a USING <", "SELECT a FROM t ORDER BY a"),
        // A grouped select's list takes no key: nothing above the grouping reads the rows.
        (
            "SELECT a, count(*) FROM t GROUP BY a ORDER BY max(b)",
            "SELECT a, count(*) FROM t WHERE true GROUP BY a ORDER BY max(b)",
        ),
        // An integer and a string sort in two orders, whatever they hold.
        ("SELECT a FROM t ORDER BY b", "SELECT a FROM t WHERE true ORDER BY s"),
        // A key the lowering does not read.
        (r#"SELECT a FROM t ORDER BY s COLLATE "C""#, r#"SELECT a FROM t WHERE true ORDER BY s COLLATE "C""#),
        // A key whose value differs from call to call is no one value, though one query spells
        // it as the other does; and no key beside it is then worth a column.
        ("SELECT a FROM t ORDER BY random()", "SELECT a FROM t ORDER BY random() ASC"),
        ("SELECT a FROM t ORDER BY random()", "SELECT a FROM t WHERE true ORDER BY random()"),
        ("SELECT a FROM t ORDER BY random(), b", "SELECT a FROM t ORDER BY random(), b + 0"),
        ("SELECT a FROM t GROUP BY a ORDER BY random()", "SELECT a FROM t GROUP BY a ORDER BY random() ASC"),
    ] {
        assert_eq!(postgres(a, b), NOT_COMPARED, "{a}\n{b}");
    }
    // One query is ordered as itself, whatever it sorts by.
    assert_eq!(postgres("SELECT a FROM t ORDER BY random()", "SELECT a FROM t ORDER BY random()"), SAME);
    // In MySQL a key that is no column is not followed into the select list.
    assert_eq!(mysql("SELECT a FROM t ORDER BY b + 1", "SELECT a FROM t WHERE true ORDER BY b + 1"), NOT_COMPARED);
    // A column that declares a collation: two columns of equal strings may sort in two orders.
    let c = r#"CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, s TEXT COLLATE "C", r TEXT);"#;
    let pg = |a: &str, b: &str| found(Dialect::Postgres, c, a, b);
    assert_eq!(pg("SELECT r FROM t ORDER BY r", "SELECT r FROM t WHERE true ORDER BY 1"), NOT_COMPARED);
    assert_eq!(pg("SELECT a FROM t ORDER BY r", "SELECT a FROM t WHERE true ORDER BY r"), NOT_COMPARED);
    assert_eq!(pg("SELECT r FROM t ORDER BY a", "SELECT r FROM t WHERE true ORDER BY a"), KEYS);
    // An integer reads no collation, and one body's column is one column.
    assert_eq!(pg("SELECT a FROM t ORDER BY a", "SELECT a FROM t WHERE true ORDER BY 1"), SAME);
    assert_eq!(pg("SELECT r FROM t ORDER BY r", "SELECT r FROM t ORDER BY 1"), SAME);
}

/// In MySQL no pair that sorts by a call whose value differs from call to call has a finding to
/// get wrong: the dialect reads its functions from a short list with no such function on it,
/// and refuses the pair, plan and finding with it. So the names PostgreSQL's rule knows
/// (`VOLATILE_FUNCTIONS`) are enough for now. The day the dialect reads one of these, this fails,
/// and the comparison of two orderings has to know the function before the pair is lowered:
/// `ORDER BY RAND()` against `ORDER BY RAND() ASC` over one body would be `same` otherwise.
#[test]
fn in_mysql_a_key_that_differs_from_call_to_call_is_refused_with_its_pair() {
    for call in [
        "RAND()",
        "RAND(1)",
        "UUID()",
        "UUID_SHORT()",
        "SYSDATE()",
        "RANDOM_BYTES(4)",
        "SLEEP(0)",
        "BENCHMARK(1, 1)",
        "LAST_INSERT_ID()",
        "ROW_COUNT()",
        "FOUND_ROWS()",
        "CONNECTION_ID()",
    ] {
        for (a, b) in [
            // One body, the two orderings spelled alike but for the direction's default.
            (format!("SELECT a FROM t ORDER BY {call}"), format!("SELECT a FROM t ORDER BY {call} ASC")),
            // Two bodies, and the call inside a longer key.
            (format!("SELECT a FROM t ORDER BY {call}"), format!("SELECT a FROM t WHERE true ORDER BY {call}")),
            (format!("SELECT a FROM t ORDER BY b + {call}"), format!("SELECT a FROM t ORDER BY b + {call} ASC")),
        ] {
            let src = pair(T, &a, &b);
            let lowered = lower_with_dialect(&src, CatalogSource::Declared, Dialect::MySql);
            assert!(
                matches!(&lowered, Err(sqleq::FrontendError::Unsupported(_))),
                "{a}\n{b}\n  lowered to a plan with the finding {:?}",
                lowered.as_ref().ok().and_then(Order::of_plan)
            );
            // What a tool with no plan is told is read off the text, which follows no key.
            assert_eq!(pair_order(&src, Dialect::MySql), NOT_COMPARED, "{a}\n{b}");
        }
    }
}

/// Two orderings that pair off key for key, by values a query does not return: the plan is the
/// pair with each such value as a column after the query's own, so a proof of it is a proof of
/// the two lists. The plan is the one the pair with the key in its select list lowers to.
#[test]
fn keys_no_returned_column_holds_are_columns_of_the_plan() {
    let plan = |a: &str, b: &str| lower_with_dialect(&pair(T, a, b), CatalogSource::Declared, Dialect::Postgres).unwrap();
    let added = |plan: &serde_json::Value| Orderings::of_plan(plan).map(|found| (found.order, found.added));
    for (a, b, with_a, with_b) in [
        // One column, named two ways, over two queries.
        ("SELECT a FROM t ORDER BY b", "SELECT a FROM t WHERE true ORDER BY b", "SELECT a, b FROM t", "SELECT a, b FROM t WHERE true"),
        ("SELECT a FROM t ORDER BY b", "SELECT a FROM t WHERE true ORDER BY t.b", "SELECT a, b FROM t", "SELECT a, b FROM t WHERE true"),
        // Two expressions: whether they are one value is the provers' to say.
        (
            "SELECT a FROM t ORDER BY a + b DESC",
            "SELECT a FROM t WHERE true ORDER BY b + a DESC",
            "SELECT a, a + b FROM t",
            "SELECT a, b + a FROM t WHERE true",
        ),
        // Only the key no column holds is added: the first is a column of both results already.
        ("SELECT a FROM t ORDER BY a, b", "SELECT a FROM t WHERE true ORDER BY 1, b", "SELECT a, b FROM t", "SELECT a, b FROM t WHERE true"),
        // Under a `*` the key comes after every column of the table.
        ("SELECT * FROM u ORDER BY a + b", "SELECT * FROM u WHERE true ORDER BY a + b", "SELECT *, a + b FROM u", "SELECT *, a + b FROM u WHERE true"),
        // `id` is the table's key, so `b` after it orders nothing and is no key of the first.
        ("SELECT a FROM t ORDER BY id, b", "SELECT a FROM t WHERE true ORDER BY id", "SELECT a, id FROM t", "SELECT a, id FROM t WHERE true"),
        // Nor is what follows it in either: only the keys that order something are added, though
        // the two orderings pair off as written too.
        ("SELECT a FROM t ORDER BY id, b", "SELECT a FROM t WHERE true ORDER BY id, a + b", "SELECT a, id FROM t", "SELECT a, id FROM t WHERE true"),
    ] {
        assert_eq!(postgres(a, b), KEYS, "{a}\n{b}");
        let (keyed, written) = (plan(a, b), plan(with_a, with_b));
        assert_eq!(keyed["queries"], written["queries"], "{a}\n{b}");
        assert_eq!(added(&keyed), Some((Order::Keys, 1)), "{a}\n{b}");
        assert!(written.get("order").is_none());
    }
    // Two keys no column holds are two columns, in the order of the clause.
    let two = plan("SELECT a FROM t ORDER BY s, b", "SELECT a FROM t WHERE true ORDER BY s, b");
    assert_eq!(two["queries"], plan("SELECT a, s, b FROM t", "SELECT a, s, b FROM t WHERE true")["queries"]);
    assert_eq!(added(&two), Some((Order::Keys, 2)));
    // A key one query returns and the other does not: the one reads its column again, above
    // what it lowered to, and the other has the key in its select list.
    let (a, b) = ("SELECT a, b FROM t ORDER BY b", "SELECT a, b FROM t WHERE true ORDER BY b + 0");
    assert_eq!(postgres(a, b), KEYS);
    let mixed = plan(a, b);
    assert_eq!(added(&mixed), Some((Order::Keys, 1)));
    assert_eq!(mixed["queries"][1], plan("SELECT a, b FROM t", "SELECT a, b, b + 0 FROM t WHERE true")["queries"][1]);
    assert_eq!(mixed["queries"][0]["project"]["source"], plan("SELECT a, b FROM t", "SELECT a, b FROM t")["queries"][0]);
    assert_eq!(mixed["queries"][0]["project"]["target"].as_array().map(Vec::len), Some(3));
    assert_eq!(mixed["queries"][0]["project"]["target"][2], mixed["queries"][0]["project"]["target"][1]);
    // The columns a tool reads a list by are the query's own, of its own width.
    assert_eq!(mixed["order"]["sorted"][0], serde_json::json!({"columns": [1], "of": 2}));
    // With a slice the sort stays, over the key as a column: nothing trims it off.
    let (a, b) = ("SELECT a FROM t ORDER BY b LIMIT 5", "SELECT a FROM t WHERE true ORDER BY b LIMIT 5");
    assert_eq!(postgres(a, b), KEYS);
    let sliced = plan(a, b);
    assert_eq!(added(&sliced), Some((Order::Keys, 1)));
    for q in sliced["queries"].as_array().unwrap() {
        assert_eq!(q["sort"]["source"]["project"]["target"].as_array().map(Vec::len), Some(2), "{q}");
    }
    // MySQL: a column, which it reads as the lowering does.
    assert_eq!(mysql("SELECT a FROM t ORDER BY b", "SELECT a FROM t WHERE true ORDER BY t.b"), KEYS);
    // One expression over one query is one value, and needs no column: the plan is the pair's own.
    assert_eq!(postgres("SELECT a FROM t ORDER BY b, a", "SELECT a FROM t ORDER BY b, 1"), SAME);
    let own = plan("SELECT a FROM t ORDER BY b, a", "SELECT a FROM t ORDER BY b, 1");
    assert_eq!(own["queries"], plan("SELECT a FROM t", "SELECT a FROM t")["queries"]);
}

/// A key the plan cannot carry: a check that passes the pair refuses it with the key as a column.
/// A `char(n)` value has an `=` no prover's equality stands for, so a plan that returns one is
/// refused, and one that only sorts its rows by it, which the plan does not say, is not. The plan
/// is then the pair's own, and its order was not compared.
#[test]
fn a_key_the_plan_cannot_carry_leaves_the_pair_as_it_was() {
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, c CHAR(3));";
    let plan = |a: &str, b: &str| lower_with_dialect(&pair(ddl, a, b), CatalogSource::Declared, Dialect::Postgres);
    let (a, b) = ("SELECT a FROM t ORDER BY c", "SELECT a FROM t WHERE true ORDER BY c");
    assert_eq!(found(Dialect::Postgres, ddl, a, b), NOT_COMPARED);
    let kept = plan(a, b).unwrap();
    assert_eq!(kept["queries"], plan("SELECT a FROM t", "SELECT a FROM t WHERE true").unwrap()["queries"]);
    assert!(kept["order"].get("added").is_none(), "{}", kept["order"]);
    let refused = plan("SELECT a, c FROM t", "SELECT a, c FROM t WHERE true").unwrap_err();
    assert!(refused.to_string().contains("bpchar"), "{refused}");
}

/// A key that holds a parameter is not put into the select list. PostgreSQL types a parameter
/// where it first meets it, and reads the select list before the `WHERE` clause and the `ORDER
/// BY` after it, so the key as a select item could type a parameter the `WHERE` clause holds
/// too. Such a pair's order is not compared; a parameter anywhere else leaves a key addable.
#[test]
fn a_key_that_holds_a_parameter_stays_where_it_is() {
    let seeded = |a: &str, b: &str| {
        let plan = lower_with_dialect(&pair(T, a, b), CatalogSource::InferredSeeded, Dialect::Postgres).unwrap();
        Order::of_plan(&plan)
    };
    for key in ["b = $1", "COALESCE(b, $1)", "CASE WHEN b = $1 THEN $2 ELSE $3 END", "(SELECT count(*) FROM u WHERE u.a = $1)"] {
        let (a, b) = (format!("SELECT a FROM t ORDER BY {key}"), format!("SELECT a FROM t WHERE true ORDER BY {key}"));
        assert_eq!(seeded(&a, &b), NOT_COMPARED, "{key}");
        let (a, b) = (format!("SELECT a FROM t WHERE a = $1 ORDER BY {key}"), format!("SELECT a FROM t WHERE $1 = a ORDER BY {key}"));
        assert_eq!(seeded(&a, &b), NOT_COMPARED, "{key}");
    }
    assert_eq!(seeded("SELECT a FROM t ORDER BY b = 1", "SELECT a FROM t WHERE true ORDER BY b = 1"), KEYS);
    assert_eq!(seeded("SELECT a FROM t WHERE a = $1 ORDER BY b", "SELECT a FROM t WHERE $1 = a ORDER BY b"), KEYS);
    // One expression over one query is one value, parameter or not, and needs no column.
    assert_eq!(seeded("SELECT a FROM t ORDER BY b = $1, a", "SELECT a FROM t ORDER BY b = $1, 1"), SAME);
}

/// For a caller that compares no order ([`sqleq::rows_alone`], `--order ignore`), no key is added:
/// the plan is the pair's own, as before the keys were read, and its order was not compared.
#[test]
fn a_caller_that_compares_no_order_gets_the_plan_of_the_rows_alone() {
    let src = pair(T, "SELECT a FROM t ORDER BY b", "SELECT a FROM t WHERE true ORDER BY b");
    let lower = || lower_with_dialect(&src, CatalogSource::Declared, Dialect::Postgres).unwrap();
    let rows = lower_with_dialect(&pair(T, "SELECT a FROM t", "SELECT a FROM t WHERE true"), CatalogSource::Declared, Dialect::Postgres).unwrap();
    {
        let _alone = sqleq::rows_alone();
        let plan = lower();
        assert_eq!(plan["queries"], rows["queries"]);
        assert_eq!(Order::of_plan(&plan), NOT_COMPARED);
        assert!(plan["order"].get("added").is_none(), "{}", plan["order"]);
    }
    // And with it dropped the keys are back.
    let plan = lower();
    assert_ne!(plan["queries"], rows["queries"]);
    assert_eq!(Order::of_plan(&plan), KEYS);
}

/// `sqleq-frontend --order ignore` is that caller: its plan has no key in it, where the plan it
/// writes unasked, or asked to compare, has. Any other value of the option is a usage error.
#[test]
fn the_binary_adds_no_key_when_asked_to_compare_no_order() {
    let dir = std::env::temp_dir().join(format!("sqleq-final-order-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("pair.sql");
    std::fs::write(&input, pair(T, "SELECT a FROM t ORDER BY b", "SELECT a FROM t WHERE true ORDER BY b")).unwrap();
    let run = |flags: &[&str]| {
        let out = dir.join("pair.json");
        let _ = std::fs::remove_file(&out);
        let ran = std::process::Command::new(env!("CARGO_BIN_EXE_sqleq-frontend")).args(flags).arg(&input).arg(&out).output().unwrap();
        let plan: Option<serde_json::Value> = std::fs::read_to_string(&out).ok().and_then(|t| serde_json::from_str(&t).ok());
        (ran.status.code(), plan, String::from_utf8_lossy(&ran.stderr).into_owned())
    };
    let width = |plan: &serde_json::Value| plan["queries"][0]["project"]["target"].as_array().map(Vec::len);
    for flags in [&[][..], &["--order", "compare"]] {
        let (code, plan, said) = run(flags);
        let plan = plan.unwrap_or_else(|| panic!("{flags:?}: no plan\n{said}"));
        assert_eq!(code, Some(0), "{said}");
        assert_eq!(plan["order"], serde_json::json!({"finding": "keys", "added": 1}), "{flags:?}");
        assert_eq!(width(&plan), Some(2), "{flags:?}");
    }
    let (code, plan, said) = run(&["--order", "ignore"]);
    let plan = plan.unwrap_or_else(|| panic!("no plan\n{said}"));
    assert_eq!(code, Some(0), "{said}");
    assert_eq!(plan["order"], serde_json::json!({"finding": "unordered", "reason": "not-compared"}));
    assert_eq!(width(&plan), Some(1));
    let (code, plan, said) = run(&["--order", "sorted"]);
    assert_eq!((code, plan), (Some(2), None), "{said}");
    assert!(said.contains("--order sorted"), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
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
    let unread = Orderings { order: Order::Unordered(Unordered::Differs), sorted: [None, None], added: 0 };
    assert_eq!(pair_orderings(&undeclared, Dialect::Postgres), Some(unread));
    assert_eq!(pair_order(&undeclared, Dialect::Postgres), DIFFERS);
    // Columns that are not of the result are none: a tool reads no list by them.
    let odd = serde_json::json!({"order": {"finding": "same", "sorted": [{"columns": [2], "of": 2}, {"columns": [], "of": 2}]}});
    assert_eq!(Orderings::of_plan(&odd), Some(Orderings { order: Order::Same, sorted: [None, None], added: 0 }));
    let read = serde_json::json!({"order": {"finding": "same", "sorted": [{"columns": [1, 0], "of": 2}, null]}});
    let want = Orderings { order: Order::Same, sorted: [Some(SortKeys { columns: vec![1, 0], width: 2 }), None], added: 0 };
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
