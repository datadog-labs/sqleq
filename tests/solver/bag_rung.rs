// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The bag congruence rung (`bagsolver`): pairs that say the same thing under bag semantics in two
//! ways, each proved pair also evaluated on random databases that keep the schema, and the pairs
//! that differ in Postgres, which it must not prove.

mod support;

use serde_json::{json, Value};
use support::*;

/// `t(k INTEGER NOT NULL, a INTEGER, v VARCHAR, flag BOOLEAN NOT NULL, opt BOOLEAN)`, key `(k)`;
/// `u(k INTEGER, w INTEGER)`, no key.
fn schemas() -> Vec<Value> {
    vec![
        table("t", &["INTEGER", "INTEGER", "VARCHAR", "BOOLEAN", "BOOLEAN"], &[false, true, true, false, true], &[&[0]]),
        table("u", &["INTEGER", "INTEGER"], &[true, true], &[]),
    ]
}

fn int(i: u32) -> Value {
    col(i, "INTEGER")
}

fn param(n: u32, ty: &str) -> Value {
    call(&format!("QP{n}"), ty, vec![lit("0", "INTEGER")])
}

fn eq(a: Value, b: Value) -> Value {
    pred("=", vec![a, b])
}

fn or(parts: Vec<Value>) -> Value {
    pred("OR", parts)
}

fn and(parts: Vec<Value>) -> Value {
    pred("AND", parts)
}

/// `SELECT k FROM t WHERE cond`.
fn ks(cond: Value) -> Value {
    project(filter(scan(0), cond), vec![int(0)])
}

fn proves(a: Value, b: Value) {
    assert!(proved(&pair(schemas(), a.clone(), b.clone())), "not proved:\n{a}\n{b}");
    agrees(&schemas(), &a, &b);
}

fn refutes(a: Value, b: Value) {
    assert!(!proved(&pair(schemas(), a.clone(), b.clone())), "proved:\n{a}\n{b}");
}

/// `UPDATE t SET v = $1 WHERE k = $2 [AND guard]`, lowered as the table's new contents.
fn update_v(guard: Option<Value>) -> Value {
    let hit = eq(int(0), param(2, "INTEGER"));
    let when = match guard {
        Some(g) => and(vec![hit, g]),
        None => hit,
    };
    let v = call("CASE", "VARCHAR", vec![when, param(1, "VARCHAR"), col(2, "VARCHAR")]);
    project(scan(0), vec![int(0), int(1), v, col(3, "BOOLEAN"), col(4, "BOOLEAN")])
}

#[test]
fn an_update_that_skips_rows_already_holding_the_value_is_the_same_update() {
    let distinct = pred("IS DISTINCT FROM", vec![col(2, "VARCHAR"), param(1, "VARCHAR")]);
    proves(update_v(None), update_v(Some(distinct)));
    // `<>` is UNKNOWN on a NULL `v`, so that row keeps NULL where the first sets `$1`.
    let ne = pred("<>", vec![col(2, "VARCHAR"), param(1, "VARCHAR")]);
    refutes(update_v(None), update_v(Some(ne)));
}

#[test]
fn the_random_databases_tell_a_differing_pair_apart() {
    // Otherwise `agrees` would check nothing.
    let ne = pred("<>", vec![col(2, "VARCHAR"), param(1, "VARCHAR")]);
    let caught = std::panic::catch_unwind(|| agrees(&schemas(), &update_v(None), &update_v(Some(ne))));
    assert!(caught.is_err(), "the random databases never told the `<>` update apart");
}

/// `g(k INTEGER NOT NULL, a INTEGER, v VARCHAR, n INTEGER NOT NULL, s VARCHAR NOT NULL)`, key `(k)`.
const G: [&str; 5] = ["INTEGER", "INTEGER", "VARCHAR", "INTEGER", "VARCHAR"];

fn guarded() -> Vec<Value> {
    vec![table("g", &G, &[false, true, true, false, false], &[&[0]])]
}

fn g(c: usize) -> Value {
    col(c as u32, G[c])
}

/// `UPDATE g SET <column c> = $n [WHERE hit [AND guard]]`, lowered as the table's new contents.
fn update_g(c: usize, n: u32, hit: Option<Value>, guard: Option<Value>) -> Value {
    let when = match (hit, guard) {
        (Some(h), Some(g)) => Some(and(vec![h, g])),
        (h, g) => h.or(g),
    };
    let new = match when {
        Some(w) => call("CASE", G[c], vec![w, param(n, G[c]), g(c)]),
        None => param(n, G[c]),
    };
    project(scan(0), (0..G.len()).map(|i| if i == c { new.clone() } else { g(i) }).collect())
}

/// The `WHERE` of the updates below: none, `k = $m` and `k > $m`.
fn hits(m: u32) -> [Option<Value>; 3] {
    [None, Some(eq(g(0), param(m, "INTEGER"))), Some(pred(">", vec![g(0), param(m, "INTEGER")]))]
}

#[test]
fn a_guard_on_the_stored_value_is_proved_however_the_parameters_are_numbered() {
    // `SET c = $n [WHERE k ? $m]` against the same with `AND c IS DISTINCT FROM $n`. The number of
    // a parameter is its name, and the order of the normalized terms follows names: with a
    // nullable `c` the proof once came and went with `n`.
    let numbered: Vec<(u32, u32)> = (1..=9).map(|n| (n, if n == 1 { 2 } else { 1 })).chain([(2, 7), (5, 7)]).collect();
    for (c, &ty) in G.iter().enumerate().skip(1) {
        for &(n, m) in &numbered {
            // The columns that are NOT NULL were proved under every numbering: three stand for all.
            if c > 2 && ![1, 2, 5].contains(&n) {
                continue;
            }
            for hit in hits(m) {
                let distinct = pred("IS DISTINCT FROM", vec![g(c), param(n, ty)]);
                let (a, b) = (update_g(c, n, hit.clone(), None), update_g(c, n, hit, Some(distinct)));
                assert!(proved(&pair(guarded(), a.clone(), b.clone())), "column {c}, ${n}, key ${m}: not proved:\n{a}\n{b}");
            }
        }
    }
    // And the two sides are the same table on the random databases: a nullable column under a
    // `WHERE`, and one that is NOT NULL without.
    for (c, hit) in [(2, hits(1)[1].clone()), (3, None)] {
        let distinct = pred("IS DISTINCT FROM", vec![g(c), param(2, G[c])]);
        agrees(&guarded(), &update_g(c, 2, hit.clone(), None), &update_g(c, 2, hit, Some(distinct)));
    }
}

#[test]
fn a_guard_that_is_not_the_stored_value_is_not_proved_under_any_numbering() {
    for c in [1, 2] {
        for (n, m) in [(1, 2), (2, 1), (5, 1), (2, 7)] {
            for hit in hits(m) {
                let whole = update_g(c, n, hit.clone(), None);
                let differs = |guard: Value| assert!(!proved(&pair(guarded(), whole.clone(), update_g(c, n, hit.clone(), Some(guard)))), "column {c}, ${n}, key ${m}");
                // `<>` is UNKNOWN on a NULL `c`: that row keeps NULL where the first stores `$n`.
                differs(pred("<>", vec![g(c), param(n, G[c])]));
                // The guard reads another column, NOT NULL and of the same type.
                differs(pred("IS DISTINCT FROM", vec![g(c + 2), param(n, G[c])]));
                // The guard is the other way round: only the rows that hold `$n` are written.
                differs(pred("IS NOT DISTINCT FROM", vec![g(c), param(n, G[c])]));
                // The guard compares with another parameter.
                differs(pred("IS DISTINCT FROM", vec![g(c), param(n + 10, G[c])]));
            }
        }
    }
}

/// `SELECT targets FROM g WHERE cond`.
fn rows(cond: Value, targets: Vec<Value>) -> Value {
    project(filter(scan(0), cond), targets)
}

fn union(parts: Vec<Value>) -> Value {
    parts.into_iter().reduce(|a, b| json!({ "union": [a, b] })).unwrap()
}

fn proves_on_g(a: Value, b: Value) {
    assert!(proved(&pair(guarded(), a.clone(), b.clone())), "not proved:\n{a}\n{b}");
    agrees(&guarded(), &a, &b);
}

fn refutes_on_g(a: Value, b: Value) {
    assert!(!proved(&pair(guarded(), a.clone(), b.clone())), "proved:\n{a}\n{b}");
}

#[test]
fn a_case_is_the_union_all_of_its_branches() {
    let positive = || pred(">", vec![g(1), lit("0", "INTEGER")]);
    let not_true = |p: Value| pred("IS NOT TRUE", vec![p]);
    // `SELECT k, CASE WHEN a > 0 THEN n ELSE a END FROM g` against
    // `SELECT k, n FROM g WHERE a > 0 UNION ALL SELECT k, a FROM g WHERE (a > 0) IS NOT TRUE`.
    let chosen = project(scan(0), vec![g(0), call("CASE", "INTEGER", vec![positive(), g(3), g(1)])]);
    let split = union(vec![rows(positive(), vec![g(0), g(3)]), rows(not_true(positive()), vec![g(0), g(1)])]);
    proves_on_g(chosen.clone(), split.clone());
    proves_on_g(split.clone(), chosen.clone());
    // The second branch written as what `IS NOT TRUE` means.
    let rest = or(vec![pred("<=", vec![g(1), lit("0", "INTEGER")]), pred("IS NULL", vec![g(1)])]);
    proves_on_g(chosen.clone(), union(vec![rows(positive(), vec![g(0), g(3)]), rows(rest, vec![g(0), g(1)])]));
    // `a <= 0` alone drops the rows whose `a` is NULL.
    let dropped = union(vec![rows(positive(), vec![g(0), g(3)]), rows(pred("<=", vec![g(1), lit("0", "INTEGER")]), vec![g(0), g(1)])]);
    refutes_on_g(chosen.clone(), dropped);
    // `a <= 1 OR a IS NULL` counts the rows whose `a` is 1 twice.
    let wide = or(vec![pred("<=", vec![g(1), lit("1", "INTEGER")]), pred("IS NULL", vec![g(1)])]);
    refutes_on_g(chosen.clone(), union(vec![rows(positive(), vec![g(0), g(3)]), rows(wide, vec![g(0), g(1)])]));
    // A branch that returns another column.
    refutes_on_g(chosen, union(vec![rows(positive(), vec![g(0), g(3)]), rows(not_true(positive()), vec![g(0), g(3)])]));
}

#[test]
fn an_update_is_the_rows_it_writes_and_the_rows_it_leaves() {
    // `UPDATE g SET a = $2 WHERE k ? $1` as the table's new contents, against the rows it writes
    // under `UNION ALL` with the rows it leaves. The condition reads `k`, which both sides return,
    // so the normalizer states it of the output row and moves it out of each branch's sum.
    for hit in hits(1).into_iter().flatten() {
        let whole = update_g(1, 2, Some(hit.clone()), None);
        let written = rows(hit.clone(), vec![g(0), param(2, "INTEGER"), g(2), g(3), g(4)]);
        let left = |cond: Value| rows(cond, (0..G.len()).map(g).collect());
        let split = union(vec![written.clone(), left(pred("IS NOT TRUE", vec![hit.clone()]))]);
        assert!(proved(&pair(guarded(), whole.clone(), split.clone())), "not proved:\n{whole}\n{split}");
        assert!(proved(&pair(guarded(), split.clone(), whole.clone())), "not proved:\n{split}\n{whole}");
        // `NOT` in the place of `IS NOT TRUE` leaves out every row when `$1` is NULL.
        let short = union(vec![written.clone(), left(pred("NOT", vec![hit.clone()]))]);
        assert!(!proved(&pair(guarded(), whole.clone(), short)), "proved:\n{whole}");
        // And the rows left, with the rows written among them, count those twice.
        let twice = union(vec![written, left(lit("TRUE", "BOOLEAN"))]);
        assert!(!proved(&pair(guarded(), whole.clone(), twice)), "proved:\n{whole}");
    }
    let hit = hits(1)[1].clone().unwrap();
    let whole = update_g(1, 2, Some(hit.clone()), None);
    let split = union(vec![
        rows(hit.clone(), vec![g(0), param(2, "INTEGER"), g(2), g(3), g(4)]),
        rows(pred("IS NOT TRUE", vec![hit]), (0..G.len()).map(g).collect()),
    ]);
    agrees(&guarded(), &whole, &split);
}

#[test]
fn a_case_of_three_branches_and_a_parameter_is_its_split_in_three() {
    let p = || pred(">", vec![g(1), param(1, "INTEGER")]);
    let q = || eq(g(1), param(1, "INTEGER"));
    let not_true = |c: Value| pred("IS NOT TRUE", vec![c]);
    // `SELECT CASE WHEN a > $1 THEN n WHEN a = $1 THEN $2 ELSE a END FROM g` against its three
    // branches, the last on `(a > $1) IS NOT TRUE AND (a = $1) IS NOT TRUE`.
    let chosen = project(scan(0), vec![call("CASE", "INTEGER", vec![p(), g(3), q(), param(2, "INTEGER"), g(1)])]);
    let branches = |middle: Value, last: Value| union(vec![rows(p(), vec![g(3)]), rows(q(), vec![middle]), rows(last, vec![g(1)])]);
    let rest = || and(vec![not_true(p()), not_true(q())]);
    proves_on_g(chosen.clone(), branches(param(2, "INTEGER"), rest()));
    // Another value in the middle branch.
    refutes_on_g(chosen.clone(), branches(param(3, "INTEGER"), rest()));
    // A last branch on `(a > $1) IS NOT TRUE` alone counts the rows whose `a` is `$1` twice.
    refutes_on_g(chosen.clone(), branches(param(2, "INTEGER"), not_true(p())));
    // And one on `a < $1 OR a IS NULL` loses every row when `$1` is NULL.
    let narrow = or(vec![pred("<", vec![g(1), param(1, "INTEGER")]), pred("IS NULL", vec![g(1)])]);
    refutes_on_g(chosen, branches(param(2, "INTEGER"), narrow));
}

#[test]
fn two_splits_of_one_table_are_the_table() {
    let over = |n: &str| pred(">", vec![g(1), lit(n, "INTEGER")]);
    let split = |n: &str| union(vec![rows(over(n), vec![g(2)]), rows(pred("IS NOT TRUE", vec![over(n)]), vec![g(2)])]);
    let whole = project(scan(0), vec![g(2)]);
    // `SELECT v FROM g WHERE a > 0 UNION ALL SELECT v FROM g WHERE (a > 0) IS NOT TRUE` is
    // `SELECT v FROM g`, and so is the split at 5.
    proves_on_g(whole.clone(), split("0"));
    proves_on_g(split("5"), split("0"));
    // `UNION` in the place of `UNION ALL` keeps one of every `v`.
    refutes_on_g(whole.clone(), distinct(split("0"), &["VARCHAR"]));
    // The same rows twice are not the rows once.
    refutes_on_g(union(vec![rows(over("0"), vec![g(2)]), rows(over("0"), vec![g(2)])]), rows(over("0"), vec![g(2)]));
    // And a table read twice is not compared row by row with the table read once.
    refutes_on_g(union(vec![whole.clone(), whole.clone()]), whole);
}

#[test]
fn a_split_of_a_join_is_the_join() {
    // `SELECT CASE WHEN u.w > 0 THEN g.a ELSE u.w END FROM g JOIN u ON g.k = u.k` against the two
    // branches, each over the same join. `g` is columns 0-4 and `u` 5-6.
    let schemas = || {
        let mut s = guarded();
        s.push(table("u", &["INTEGER", "INTEGER"], &[true, true], &[]));
        s
    };
    let (w, a) = (|| col(6, "INTEGER"), || g(1));
    let join = |on: Value| json!({ "join": { "kind": "INNER", "left": scan(0), "right": scan(1), "condition": on } });
    let on_key = || eq(g(0), col(5, "INTEGER"));
    let positive = || pred(">", vec![w(), lit("0", "INTEGER")]);
    let chosen = project(join(on_key()), vec![call("CASE", "INTEGER", vec![positive(), a(), w()])]);
    let split = |second: Value| {
        union(vec![
            project(filter(join(on_key()), positive()), vec![a()]),
            project(filter(second, pred("IS NOT TRUE", vec![positive()])), vec![w()]),
        ])
    };
    let same = split(join(on_key()));
    assert!(proved(&pair(schemas(), chosen.clone(), same.clone())), "not proved:\n{chosen}\n{same}");
    agrees(&schemas(), &chosen, &same);
    // The second branch joins on another column.
    let other = split(join(eq(g(1), col(5, "INTEGER"))));
    assert!(!proved(&pair(schemas(), chosen.clone(), other.clone())), "proved:\n{chosen}\n{other}");
}

#[test]
fn an_in_list_the_disjunction_implies_changes_nothing() {
    // `SELECT a, count(a) FROM t WHERE (a = $1 AND k < $2) OR a = $3 GROUP BY a`, and the same with
    // `a IN ($1, $3) AND` in front.
    let disjunction = || or(vec![and(vec![eq(int(1), param(1, "INTEGER")), pred("<", vec![int(0), param(2, "INTEGER")])]), eq(int(1), param(3, "INTEGER"))]);
    let in_list = or(vec![eq(int(1), param(1, "INTEGER")), eq(int(1), param(3, "INTEGER"))]);
    let counted = |cond| group(project(filter(scan(0), cond), vec![int(1)]), vec![int(0)], vec![agg("COUNT", "INTEGER", vec![int(0)])]);
    proves(counted(disjunction()), counted(and(vec![in_list, disjunction()])));
}

#[test]
fn a_repeated_disjunct_is_one_disjunct() {
    let is_null = || pred("IS NULL", vec![col(2, "VARCHAR")]);
    proves(ks(or(vec![is_null(), is_null()])), ks(is_null()));
}

#[test]
fn a_boolean_is_true_false_or_null() {
    let count = |cond| group(project(filter(scan(0), cond), vec![int(0)]), vec![], vec![agg("COUNT", "INTEGER", vec![])]);
    let either = |c: u32| or(vec![eq(col(c, "BOOLEAN"), lit("TRUE", "BOOLEAN")), eq(col(c, "BOOLEAN"), lit("FALSE", "BOOLEAN"))]);
    let held = || eq(int(1), param(1, "INTEGER"));
    // `flag` is NOT NULL, so `flag IN (TRUE, FALSE)` holds on every row.
    proves(count(held()), count(and(vec![held(), either(3)])));
    // `opt` may be NULL, and then it does not.
    refutes(count(held()), count(and(vec![held(), either(4)])));
    // `opt IS NOT NULL` is `opt IS TRUE OR opt IS FALSE` (the frontend writes `x IS FALSE` as
    // `(NOT x) IS TRUE`).
    let is_true = |x: Value| pred("IS TRUE", vec![x]);
    let opt = || col(4, "BOOLEAN");
    proves(ks(pred("IS NOT NULL", vec![opt()])), ks(or(vec![is_true(opt()), is_true(pred("NOT", vec![opt()]))])));
}

#[test]
fn is_not_distinct_from_is_equality_or_both_null() {
    let a = || int(1);
    let p = || param(1, "INTEGER");
    let a_null = || pred("IS NULL", vec![a()]);
    proves(ks(or(vec![eq(a(), p()), a_null()])), ks(or(vec![pred("IS NOT DISTINCT FROM", vec![a(), p()]), a_null()])));
}

#[test]
fn a_self_join_on_a_key_with_is_not_distinct_from_is_the_table() {
    // `SELECT a.k, b.v FROM t a JOIN t b ON a.k = b.k AND a.v IS NOT DISTINCT FROM b.v` against
    // `SELECT k, v FROM t`: the key makes the two rows one, and a nullable `v` is not distinct
    // from itself. As a sum of two cases the predicate split the row in two, and nothing merged
    // `X·[v = NULL] + X·¬[v = NULL]` back (#241). `t` is columns 0-4 and its second copy 5-9.
    let not_distinct = |a: u32, b: u32| pred("IS NOT DISTINCT FROM", vec![int(a), int(b)]);
    let self_join = |on: Value| {
        project(json!({ "join": { "kind": "INNER", "left": scan(0), "right": scan(0), "condition": on } }), vec![int(0), int(6)])
    };
    let table = project(scan(0), vec![int(0), int(1)]);
    proves(self_join(and(vec![eq(int(0), int(5)), not_distinct(1, 6)])), table.clone());
    // On one table: `v IS NOT DISTINCT FROM v` keeps every row.
    proves(ks(not_distinct(1, 1)), project(scan(0), vec![int(0)]));
    // `=` in its place is UNKNOWN on a NULL `v`, and the row goes.
    refutes(self_join(and(vec![eq(int(0), int(5)), eq(int(1), int(6))])), table.clone());
    // And on a column that is no key the join pairs every two rows that agree.
    refutes(self_join(and(vec![eq(int(1), int(6)), not_distinct(1, 6)])), table);
}

#[test]
fn what_differs_is_not_proved() {
    // `a IS NOT NULL OR a > 0` keeps a = -1-like rows that `a > 0` drops.
    let gt = || pred(">", vec![int(1), lit("0", "INTEGER")]);
    refutes(ks(or(vec![pred("IS NOT NULL", vec![int(1)]), gt()])), ks(gt()));
    // The sum of two CASEs is not one CASE: where both conditions hold it adds both values.
    let (p, q) = (|| eq(int(1), param(1, "INTEGER")), || eq(int(0), param(2, "INTEGER")));
    let zero = || lit("0", "INTEGER");
    let added = call("+", "INTEGER", vec![call("CASE", "INTEGER", vec![p(), int(1), zero()]), call("CASE", "INTEGER", vec![q(), int(0), zero()])]);
    let chosen = call("CASE", "INTEGER", vec![p(), int(1), q(), int(0), zero()]);
    refutes(project(scan(0), vec![added]), project(scan(0), vec![chosen]));
    // A join to a table without a key counts a row once per match; `IN` counts it once.
    let joined = project(json!({ "join": { "kind": "INNER", "left": scan(0), "right": scan(1), "condition": eq(int(0), int(5)) } }), vec![int(1)]);
    let member = project(filter(scan(0), json!({ "operator": "IN", "type": "BOOLEAN", "operand": [int(0)], "query": project(scan(1), vec![int(5)]) })), vec![int(1)]);
    refutes(joined, member);
}
