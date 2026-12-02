// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The bounded refuter (`bounded`): pairs that differ, each with the bound its smallest instance
//! needs and with the instance replayed by the evaluator; pairs that do not, which have no
//! instance; and a sweep of a pool of queries against every small database, where the search must
//! find an instance whenever one of those databases tells a pair apart.

mod support;

use std::collections::HashMap;

use serde_json::{json, Value};
use sqleq::solver::bounded::{refute, Config, Instance, Outcome, ABSTRACTED};
use sqleq::solver::eval::{Db, Env};
use sqleq::solver::ir::Input;
use sqleq::solver::translate::{translate_input, Query, OUT_VAR_ID};
use sqleq::solver::uterm::{UConst, UTerm};
use support::*;

/// `t(k INTEGER NOT NULL, a INTEGER, v VARCHAR)`, key `(k)`; `u(k INTEGER, w INTEGER)`, no key;
/// `hotel(id INTEGER, star INTEGER, price INTEGER)`, no key; `b(id VARBINARY NOT NULL, n INTEGER)`,
/// no key, where `id` is of a type whose `=` is identity (a `uuid`, say).
fn schemas() -> Vec<Value> {
    let mut b = table("b", &["VARBINARY", "INTEGER"], &[false, true], &[]);
    b["opaque_identity"] = json!([true, false]);
    vec![
        table("t", &["INTEGER", "INTEGER", "VARCHAR"], &[false, true, true], &[&[0]]),
        table("u", &["INTEGER", "INTEGER"], &[true, true], &[]),
        table("hotel", &["INTEGER", "INTEGER", "INTEGER"], &[true, true, true], &[]),
        b,
    ]
}

fn int(i: u32) -> Value {
    col(i, "INTEGER")
}

fn num(n: i64) -> Value {
    lit(&n.to_string(), "INTEGER")
}

fn eq(a: Value, b: Value) -> Value {
    pred("=", vec![a, b])
}

fn join(kind: &str, left: Value, right: Value, on: Value) -> Value {
    json!({ "join": { "kind": kind, "left": left, "right": right, "condition": on } })
}

fn input(a: Value, b: Value) -> Input {
    Input::parse(&json!({ "schemas": schemas(), "queries": [a, b] })).expect("an input")
}

fn search(a: &Value, b: &Value, bound: usize) -> (Outcome, usize, [Query; 2]) {
    let input = input(a.clone(), b.clone());
    let report = refute(&input, &Config { bound, ..Config::default() });
    (report.outcome, report.bound, translate_input(&input).expect("translates"))
}

/// The instance found within `bound`, and the bound it was found at. It is exact, and the
/// evaluator gives the two terms the multiplicities the model does, which differ.
fn model(a: Value, b: Value, bound: usize) -> (Instance, usize) {
    let (outcome, at, queries) = search(&a, &b, bound);
    let Outcome::Model(m) = outcome else { panic!("no model within {bound}: {outcome:?}") };
    assert!(m.inexact.is_empty(), "inexact: {:?}", m.inexact);
    assert_eq!(m.replay(&queries), Ok(m.counts), "the evaluator disagrees with the model on {m:?}");
    assert_ne!(m.counts[0], m.counts[1]);
    (*m, at)
}

fn no_model(a: Value, b: Value, bound: usize) {
    let (outcome, _, _) = search(&a, &b, bound);
    assert_eq!(outcome, Outcome::NoModel);
}

/// The pairs the SQLution paper explains itself with, `u` standing for its `stu(id, age)`. Its
/// third, `SELECT a FROM r` against `SELECT DISTINCT a FROM r`, is the next test.
#[test]
fn the_papers_examples() {
    let lt = |c: u32, n: i64| pred("<", vec![int(c), num(n)]);
    // (SELECT * FROM hotel WHERE star < 4) UNION ALL (SELECT * FROM hotel WHERE price < 500)
    // against  SELECT * FROM hotel WHERE star < 4: a cheap hotel.
    let cheap_or_plain = json!({ "union": [filter(scan(2), lt(1, 4)), filter(scan(2), lt(2, 500))] });
    let (m, bound) = model(cheap_or_plain, filter(scan(2), lt(1, 4)), 2);
    assert_eq!(bound, 1);
    assert!(m.tables["hotel"].iter().any(|(row, _)| matches!(row[2], UConst::Int(price) if price < 500)), "{m:?}");
    // SELECT id FROM stu WHERE age > 18  against  WHERE age + 4 > 22: the same rows.
    let adults = project(filter(scan(1), pred(">", vec![int(1), num(18)])), vec![int(0)]);
    let shifted = pred(">", vec![call("+", "INTEGER", vec![int(1), num(4)]), num(22)]);
    no_model(adults, project(filter(scan(1), shifted), vec![int(0)]), 2);
    // SELECT id FROM (SELECT * FROM stu UNION ALL SELECT * FROM stu), whose sum ranges over a sum
    // of two table atoms, against SELECT id FROM stu: each row twice.
    let twice = project(json!({ "union": [scan(1), scan(1)] }), vec![int(0)]);
    let (m, bound) = model(twice, project(scan(1), vec![int(0)]), 2);
    assert_eq!(bound, 1);
    assert_eq!(m.counts[0], 2 * m.counts[1]);
}

#[test]
fn distinct_over_a_bag_falls_at_one_row() {
    // SELECT k FROM u  against  SELECT DISTINCT k FROM u: one row, twice.
    let plain = project(scan(1), vec![int(0)]);
    let (m, bound) = model(plain.clone(), distinct(plain, &["INTEGER"]), 3);
    assert_eq!(bound, 1);
    assert!(m.tables["u"].iter().any(|(_, n)| *n >= 2), "{m:?}");
}

#[test]
fn distinct_over_a_keyed_table_needs_two_rows() {
    // SELECT a FROM t  against  SELECT DISTINCT a FROM t: no row of t occurs twice, so two rows
    // that share `a`.
    let plain = project(scan(0), vec![int(1)]);
    no_model(plain.clone(), distinct(plain.clone(), &["INTEGER"]), 1);
    let (m, bound) = model(plain.clone(), distinct(plain, &["INTEGER"]), 3);
    assert_eq!(bound, 2);
    let rows = &m.tables["t"];
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].0[1], rows[1].0[1]);
    assert_ne!(rows[0].0[0], rows[1].0[0]);
}

#[test]
fn a_key_is_already_distinct() {
    let plain = project(scan(0), vec![int(0)]);
    no_model(plain.clone(), distinct(plain, &["INTEGER"]), 3);
}

#[test]
fn counts_of_two_nullable_columns() {
    // SELECT COUNT(k) FROM u  against  SELECT COUNT(w) FROM u: a NULL in one of them.
    let count = |c: u32| group(scan(1), vec![], vec![agg("COUNT", "INTEGER", vec![int(c)])]);
    let (m, bound) = model(count(0), count(1), 2);
    assert_eq!(bound, 1);
    assert!(m.tables["u"].iter().any(|(row, _)| row.contains(&UConst::Null)), "{m:?}");
}

#[test]
fn a_boundary_value() {
    // WHERE w > 0  against  WHERE w >= 0: a row with w = 0.
    let filtered = |op: &str| project(filter(scan(1), pred(op, vec![int(1), num(0)])), vec![int(0)]);
    let (m, _) = model(filtered(">"), filtered(">="), 2);
    assert!(m.tables["u"].iter().any(|(row, _)| row[1] == UConst::Int(0)), "{m:?}");
}

#[test]
fn a_sum_reads_its_values() {
    // SELECT SUM(w) FROM u WHERE w > 0  against  SELECT SUM(w) FROM u.
    let sum = |source: Value| group(source, vec![], vec![agg("SUM", "INTEGER", vec![int(1)])]);
    model(sum(filter(scan(1), pred(">", vec![int(1), num(0)]))), sum(scan(1)), 2);
    // SELECT SUM(w) FROM u  against  SELECT COUNT(w) FROM u.
    model(sum(scan(1)), group(scan(1), vec![], vec![agg("COUNT", "INTEGER", vec![int(1)])]), 2);
}

#[test]
fn a_having_over_a_count() {
    // SELECT k FROM u GROUP BY k HAVING COUNT(w) <= 2  against  HAVING COUNT(w) < 2: a group of
    // two. The replay needs the count itself among the values the evaluator ranges a group over.
    let having = |op: &str| {
        let grouped = group(scan(1), vec![int(0)], vec![agg("COUNT", "INTEGER", vec![int(1)])]);
        project(filter(grouped, pred(op, vec![int(1), num(2)])), vec![int(0)])
    };
    let (m, _) = model(having("<="), having("<"), 2);
    assert!(m.computed.contains(&UConst::Int(2)), "{m:?}");
}

#[test]
fn a_count_past_ten_needs_eleven_copies() {
    // SELECT k FROM u GROUP BY k HAVING COUNT(*) > 10  against  HAVING COUNT(w) > 10: one row with
    // a NULL `w`, eleven times. The bound is on a table's distinct rows, not on its rows.
    let having = |counted: Vec<Value>| {
        let grouped = group(scan(1), vec![int(0)], vec![agg("COUNT", "INTEGER", counted)]);
        project(filter(grouped, pred(">", vec![int(1), num(10)])), vec![int(0)])
    };
    let (m, bound) = model(having(vec![]), having(vec![int(1)]), 2);
    assert_eq!(bound, 1);
    assert!(m.tables["u"].iter().any(|(_, n)| *n >= 11), "{m:?}");
}

#[test]
fn an_inner_join_against_a_left_join() {
    // SELECT t.k FROM t JOIN u ON u.k = t.k  against the LEFT JOIN: a row of t with no match.
    let joined = |kind: &str| project(join(kind, scan(0), scan(1), eq(int(3), int(0))), vec![int(0)]);
    let (m, bound) = model(joined("INNER"), joined("LEFT"), 2);
    assert_eq!(bound, 1);
    assert_eq!(m.tables["t"].len(), 1);
}

#[test]
fn a_parameter_gets_a_value() {
    // WHERE w = $1  against  WHERE w >= $1.
    let param = || call("QP1", "INTEGER", vec![num(0)]);
    let filtered = |op: &str| project(filter(scan(1), pred(op, vec![int(1), param()])), vec![int(0)]);
    // The instance says what the parameter is (and whether it is NULL, a symbol of its own).
    let (m, _) = model(filtered("="), filtered(">="), 2);
    assert!(m.symbols.iter().any(|(s, _)| matches!(s, UTerm::Func { name, .. } if name.starts_with("QP1"))), "{m:?}");
}

#[test]
fn a_text_parameter_may_be_null() {
    // WHERE v = $1  against  WHERE $1 IS NULL OR v = $1: the parameter is NULL. Whether it is NULL
    // is a symbol named after the parameter's type and is a number all the same.
    let param = || call("QP1", "VARCHAR", vec![num(0)]);
    let matches = || eq(col(2, "VARCHAR"), param());
    let strict = project(filter(scan(0), matches()), vec![int(0)]);
    let lax = project(filter(scan(0), pred("OR", vec![pred("IS NULL", vec![param()]), matches()])), vec![int(0)]);
    let (m, bound) = model(strict.clone(), lax.clone(), 2);
    assert_eq!(bound, 1);
    assert_eq!(m.counts, [0, 1]);
    let flag = m.symbols.iter().find(|(s, _)| matches!(s, UTerm::Func { name, .. } if name.starts_with("isnull:QP1")));
    assert_eq!(flag.map(|(_, v)| v), Some(&UConst::Int(1)), "{m:?}");
    // Told that no parameter is NULL, the search finds nothing.
    let cfg = Config { bound: 2, null_parameters: false, ..Config::default() };
    assert_eq!(refute(&input(strict, lax), &cfg).outcome, Outcome::NoModel);
    // SELECT COUNT($1) FROM t  against  SELECT COUNT(*) FROM t: a NULL parameter again, which only
    // the flag can say; the parameter's value is no way round it.
    let of_param = group(project(scan(0), vec![param()]), vec![], vec![agg("COUNT", "INTEGER", vec![col(0, "VARCHAR")])]);
    let of_rows = group(scan(0), vec![], vec![agg("COUNT", "INTEGER", vec![])]);
    let (m, _) = model(of_param.clone(), of_rows.clone(), 2);
    let flag = m.symbols.iter().find(|(s, _)| matches!(s, UTerm::Func { name, .. } if name.starts_with("isnull:QP1")));
    assert_eq!(flag.map(|(_, v)| v), Some(&UConst::Int(1)), "{m:?}");
    assert_eq!(refute(&input(of_param, of_rows), &cfg).outcome, Outcome::NoModel);
}

#[test]
fn a_value_of_an_uninterpreted_type_is_a_placeholder() {
    // SELECT id FROM b WHERE n > 0  against  SELECT id FROM b: `id` is a binary string, which the
    // model tells apart from other values and no more. The instance names it and stays exact.
    let id = || col(0, "VARBINARY");
    let (m, _) = model(project(filter(scan(3), pred(">", vec![int(1), num(0)])), vec![id()]), project(scan(3), vec![id()]), 2);
    assert_eq!(m.out, vec![UConst::Str("?0".into())], "{m:?}");
    assert!(m.tables["b"].iter().any(|(row, _)| row[0] == m.out[0]), "{m:?}");
    // SELECT x.n FROM b x JOIN b y ON x.id = y.id  against the cross join: two rows whose ids
    // differ, which are two placeholders.
    let joined = |on: Value| project(join("INNER", scan(3), scan(3), on), vec![int(1)]);
    let (m, bound) = model(joined(eq(id(), col(2, "VARBINARY"))), joined(lit("TRUE", "BOOLEAN")), 2);
    assert_eq!(bound, 2);
    let ids: Vec<&UConst> = m.tables["b"].iter().map(|(row, _)| &row[0]).collect();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1], "{m:?}");
    assert!(ids.iter().all(|id| matches!(id, UConst::Str(s) if s.starts_with('?'))), "{m:?}");
}

#[test]
fn a_values_list_joins_once_per_row() {
    // SELECT k FROM u WHERE w = 7  against  SELECT k FROM u JOIN (VALUES (7, 10), (7, 11)) v(x, y)
    // ON w = x: a row with w = 7 comes out twice. The list's 10 and 11 are in no table, and the
    // replay lets the list's variable range over them all the same.
    let values = json!({ "values": { "schema": ["INTEGER", "INTEGER"], "content": [[num(7), num(10)], [num(7), num(11)]] } });
    let joined = project(join("INNER", scan(1), values, eq(int(1), int(2))), vec![int(0)]);
    let filtered = project(filter(scan(1), eq(int(1), num(7))), vec![int(0)]);
    let (m, bound) = model(filtered, joined, 2);
    assert_eq!(bound, 1);
    assert_eq!(m.counts[1], 2 * m.counts[0], "{m:?}");
}

#[test]
fn an_integer_is_one_of_64_bits() {
    // WHERE k <= 9223372036854775807 keeps every row of a NOT NULL column, and `<` drops the one
    // that holds the largest integer there is.
    let most = |op: &str| project(filter(scan(0), pred(op, vec![int(0), num(i64::MAX)])), vec![int(0)]);
    let every = project(scan(0), vec![int(0)]);
    no_model(most("<="), every.clone(), 2);
    let (m, _) = model(most("<"), every, 2);
    assert!(m.tables["t"].iter().any(|(row, _)| row[0] == UConst::Int(i64::MAX)), "{m:?}");
}

#[test]
fn pairs_that_say_the_same_have_no_instance() {
    let and = |x: Value, y: Value| pred("AND", vec![x, y]);
    // Conjuncts in either order.
    let both = |x: Value, y: Value| project(filter(scan(1), and(x, y)), vec![int(0)]);
    no_model(both(eq(int(0), num(1)), eq(int(1), num(2))), both(eq(int(1), num(2)), eq(int(0), num(1))), 3);
    // w > 0  against  NOT (w <= 0): a NULL fails both.
    let positive = project(filter(scan(1), pred(">", vec![int(1), num(0)])), vec![int(1)]);
    let not_le = project(filter(scan(1), pred("NOT", vec![pred("<=", vec![int(1), num(0)])])), vec![int(1)]);
    no_model(positive, not_le, 3);
    // A join either way round: t is columns 0-2 and u 3-4, or u 0-1 and t 2-4.
    let tu = project(join("INNER", scan(0), scan(1), eq(int(3), int(0))), vec![int(0), int(4)]);
    let ut = project(join("INNER", scan(1), scan(0), eq(int(0), int(2))), vec![int(2), int(1)]);
    no_model(tu, ut, 2);
    // A grouped sum, and the same under an identity projection.
    let grouped = group(scan(1), vec![int(0)], vec![agg("SUM", "INTEGER", vec![int(1)])]);
    no_model(grouped.clone(), project(grouped, vec![int(0), int(1)]), 2);
    // CASE WHEN w > 1 THEN TRUE ELSE NULL END  against  (w > 1) OR NULL. Whether the CASE is NULL
    // is a sum of two products here, not a product of 0/1 factors: it still guards the value.
    let gt = || pred(">", vec![int(1), num(1)]);
    let null = || lit("NULL", "BOOLEAN");
    let case = project(scan(1), vec![call("CASE", "BOOLEAN", vec![gt(), lit("TRUE", "BOOLEAN"), null()])]);
    no_model(case, project(scan(1), vec![pred("OR", vec![gt(), null()])]), 2);
}

#[test]
fn a_function_of_literals_makes_a_candidate() {
    // SELECT CAST(1 AS VARCHAR) FROM u  against  SELECT 'x' FROM u: the cast has one value, which
    // the model is free to choose, unlike a parameter's.
    let (outcome, _, _) = search(&project(scan(1), vec![cast("VARCHAR", num(1))]), &project(scan(1), vec![lit("x", "VARCHAR")]), 1);
    let Outcome::Model(m) = outcome else { panic!("no model: {outcome:?}") };
    assert!(!m.inexact.is_empty(), "{m:?}");
}

#[test]
fn an_uninterpreted_function_makes_a_candidate() {
    // WHERE CAST(w AS VARCHAR) = 'x'  against  WHERE w = 1: the model chooses what the cast
    // returns, so the instance is marked and is not replayed.
    let cast_eq = project(filter(scan(1), eq(cast("VARCHAR", int(1)), lit("x", "VARCHAR"))), vec![int(0)]);
    let plain = project(filter(scan(1), eq(int(1), num(1))), vec![int(0)]);
    let (outcome, _, queries) = search(&cast_eq, &plain, 2);
    let Outcome::Model(m) = outcome else { panic!("no model: {outcome:?}") };
    assert!(!m.inexact.is_empty());
    assert!(!m.inexact.contains(ABSTRACTED));
    assert!(m.replay(&queries).is_err());
}

/// One-column INTEGER queries over `u`, as (name, plan).
fn pool() -> Vec<(&'static str, Value)> {
    let k = || vec![int(0)];
    let only = |cond: Value| project(filter(scan(1), cond), k());
    let scalar_agg = |op: &str, c: u32| group(scan(1), vec![], vec![agg(op, "INTEGER", vec![int(c)])]);
    vec![
        ("k", project(scan(1), k())),
        ("distinct k", distinct(project(scan(1), k()), &["INTEGER"])),
        ("k where w > 0", only(pred(">", vec![int(1), num(0)]))),
        ("k where w >= 0", only(pred(">=", vec![int(1), num(0)]))),
        ("k where w is not null", only(pred("IS NOT NULL", vec![int(1)]))),
        ("k where w = k", only(eq(int(1), int(0)))),
        ("count(w)", scalar_agg("COUNT", 1)),
        ("count(k)", scalar_agg("COUNT", 0)),
        ("sum(w)", scalar_agg("SUM", 1)),
        ("max(k)", scalar_agg("MAX", 0)),
        // Under the EXISTS the outer row is columns 0-1 and the inner one 2-3.
        ("k where exists w = k'", only(exists(project(filter(scan(1), eq(int(2), int(1))), vec![num(1)])))),
        ("a.k join b on a.w = b.k", project(join("INNER", scan(1), scan(1), eq(int(1), int(2))), k())),
        ("a.k left join b on a.w = b.k", project(join("LEFT", scan(1), scan(1), eq(int(1), int(2))), k())),
        ("b.w left join b on a.w = b.k", project(join("LEFT", scan(1), scan(1), eq(int(1), int(2))), vec![int(3)])),
        ("k union all k where w > 0", json!({ "union": [project(scan(1), k()), only(pred(">", vec![int(1), num(0)]))] })),
        ("k except k where w > 0", json!({ "except": [project(scan(1), k()), only(pred(">", vec![int(1), num(0)]))] })),
        ("k intersect w", json!({ "intersect": [project(scan(1), k()), project(scan(1), vec![int(1)])] })),
        ("k group by k", group(scan(1), k(), vec![])),
        ("k + w", project(scan(1), vec![call("+", "INTEGER", vec![int(0), int(1)])])),
        ("case when w > 0 then k end", {
            let positive = pred(">", vec![int(1), num(0)]);
            project(scan(1), vec![call("CASE", "INTEGER", vec![positive, int(0), lit("NULL", "INTEGER")])])
        }),
        ("case when w is null then 0 else k end", {
            let missing = pred("IS NULL", vec![int(1)]);
            project(scan(1), vec![call("CASE", "INTEGER", vec![missing, num(0), int(0)])])
        }),
    ]
}

/// Every database over `u` with at most two distinct rows of values in {NULL, 0, 1}, each once or
/// twice.
fn small_databases() -> Vec<Vec<Vec<UConst>>> {
    let values = [UConst::Null, UConst::Int(0), UConst::Int(1)];
    let tuples: Vec<Vec<UConst>> = values.iter().flat_map(|x| values.iter().map(move |y| vec![x.clone(), y.clone()])).collect();
    let mut dbs = vec![Vec::new()];
    for (i, first) in tuples.iter().enumerate() {
        for n in 1..=2 {
            dbs.push(vec![first.clone(); n]);
            for second in &tuples[i + 1..] {
                for m in 1..=2 {
                    let mut rows = vec![first.clone(); n];
                    rows.extend(vec![second.clone(); m]);
                    dbs.push(rows);
                }
            }
        }
    }
    dbs
}

/// The result of `q` on `rows` as the multiplicity of each candidate output value.
fn result(q: &Query, rows: &[Vec<UConst>], outs: &[UConst]) -> Vec<i64> {
    let tables = HashMap::from([("u".to_string(), rows.to_vec()), ("t".to_string(), Vec::new())]);
    let db = Db::new(tables, outs.to_vec(), q.widths.clone());
    outs.iter()
        .map(|out| {
            let mut env: Env = HashMap::from([(OUT_VAR_ID, vec![out.clone()])]);
            db.count(&q.term, &mut env).expect("evaluates")
        })
        .collect()
}

#[test]
fn every_small_database_that_tells_a_pair_apart_is_found() {
    let pool = pool();
    let dbs = small_databases();
    // Every value a result over those databases can hold: a column value, a count or a sum.
    let outs: Vec<UConst> = std::iter::once(UConst::Null).chain((0..=4).map(UConst::Int)).collect();
    let translated: Vec<Query> = pool
        .iter()
        .map(|(_, q)| {
            let [a, _] = translate_input(&input(q.clone(), q.clone())).expect("translates");
            a
        })
        .collect();
    let results: Vec<Vec<Vec<i64>>> = translated.iter().map(|q| dbs.iter().map(|rows| result(q, rows, &outs)).collect()).collect();
    let (mut found, mut apart) = (0, 0);
    for i in 0..pool.len() {
        for j in i + 1..pool.len() {
            let differ = results[i] != results[j];
            let (outcome, _, queries) = search(&pool[i].1, &pool[j].1, 2);
            match outcome {
                Outcome::Model(m) => {
                    found += 1;
                    assert!(m.inexact.is_empty(), "{} / {}: {:?}", pool[i].0, pool[j].0, m.inexact);
                    assert_eq!(m.replay(&queries), Ok(m.counts), "{} / {}: {m:?}", pool[i].0, pool[j].0);
                    assert_ne!(m.counts[0], m.counts[1]);
                }
                Outcome::NoModel => assert!(!differ, "{} / {}: a small database tells them apart", pool[i].0, pool[j].0),
                Outcome::Unknown(why) => panic!("{} / {}: {why}", pool[i].0, pool[j].0),
            }
            apart += differ as usize;
        }
    }
    // The sweep is not vacuous either way.
    assert!(apart > 50, "{apart}");
    assert!(found >= apart, "{found} < {apart}");
}
