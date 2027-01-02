// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The encoding end to end over hand-built IR, in the shapes the frontend emits: what it proves,
//! what it refutes with an exact model, what it answers under uninterpreted symbols, what it
//! refuses, and where the two semantics part.

use std::cell::RefCell;

use serde_json::{json, Value};
use sqleq::cvc5::{check, check_asking, check_bounded, check_bounded_with, smt2, sources_at};
use sqleq::cvc5::{Bounded, Failure, Model, Options, Outcome, Refusal, Semantics};
use sqleq::ir::{Input, TranslateError};

fn table(name: &str, types: &[&str], nullable: &[bool], key: &[&[usize]]) -> Value {
    json!({ "name": name, "types": types, "nullable": nullable, "key": key })
}
fn col(index: u32, ty: &str) -> Value {
    json!({ "column": index, "type": ty })
}
fn lit(value: &str, ty: &str) -> Value {
    json!({ "operator": value, "operand": [], "type": ty })
}
fn call(op: &str, ty: &str, operand: Vec<Value>) -> Value {
    json!({ "operator": op, "type": ty, "operand": operand })
}
fn pred(op: &str, operand: Vec<Value>) -> Value {
    call(op, "BOOLEAN", operand)
}
fn scan(i: usize) -> Value {
    json!({ "scan": i })
}
fn project(source: Value, target: Vec<Value>) -> Value {
    json!({ "project": { "source": source, "target": target } })
}
fn filter(source: Value, condition: Value) -> Value {
    json!({ "filter": { "source": source, "condition": condition } })
}
fn group(source: Value, keys: Vec<Value>, function: Vec<Value>) -> Value {
    json!({ "group": { "source": source, "keys": keys, "function": function } })
}
fn agg(op: &str, ty: &str, operand: Vec<Value>) -> Value {
    json!({ "operator": op, "type": ty, "distinct": false, "ignoreNulls": true, "operand": operand })
}
fn join(left: Value, right: Value, kind: &str, condition: Value) -> Value {
    json!({ "join": { "left": left, "right": right, "kind": kind, "condition": condition } })
}

fn opts(sem: Semantics) -> Options {
    Options { semantics: sem, timeout_ms: Some(20_000), ..Options::default() }
}

/// One solver at a time, in this process. The harness runs these tests on several threads, and
/// two cvc5 solvers alive at once are not safe everywhere: on some CI runners the test binary was
/// aborted by the allocator, `double free or corruption (out)`, a few tests in (#335). Nothing in
/// the tests' answers changes: each still builds its own term manager and solver. `sqleq-cvc5`
/// answers one row at a time.
static ONE_SOLVER: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Run `f`, which drives cvc5, while no other test does. A test that failed while it held the lock
/// leaves nothing of cvc5's behind it, so the next takes the lock all the same.
fn solo<T>(f: impl FnOnce() -> T) -> T {
    let _held = ONE_SOLVER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    f()
}

fn run(sem: Semantics, schemas: Vec<Value>, a: Value, b: Value) -> Result<Outcome, Failure> {
    let input = Input::parse(&json!({ "schemas": schemas, "queries": [a, b] })).expect("well-formed");
    solo(|| check(&input, &opts(sem)))
}

fn both(schemas: Vec<Value>, a: Value, b: Value) -> [Result<Outcome, Failure>; 2] {
    [run(Semantics::Bags, schemas.clone(), a.clone(), b.clone()), run(Semantics::Sets, schemas, a, b)]
}

/// `t(a INTEGER, b VARCHAR)`, both nullable, no key.
fn t() -> Vec<Value> {
    vec![table("t", &["INTEGER", "VARCHAR"], &[true, true], &[])]
}

#[test]
fn a_filter_dropped_is_refuted_with_an_exact_model() {
    let a_is_one = pred("=", vec![col(0, "INTEGER"), lit("1", "INTEGER")]);
    for r in both(t(), filter(scan(0), a_is_one), scan(0)) {
        match r {
            Ok(Outcome::Different { model, exact }) => {
                assert!(exact);
                assert_eq!(model.tables.len(), 1);
                assert_eq!(model.tables[0].name, "t");
                assert!(!model.tables[0].rows.is_empty(), "{}", model.summary());
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_bare_order_by_is_a_proof_and_a_row_slice_a_refusal() {
    let sorted = json!({ "sort": { "source": scan(0), "collation": [[0, "INTEGER", "ASCENDING NULLS LAST"]] } });
    for r in both(t(), scan(0), sorted) {
        assert_eq!(r, Ok(Outcome::Equivalent));
    }
    let limited = json!({ "sort": { "source": scan(0), "collation": [], "limit": lit("1", "INTEGER") } });
    for r in both(t(), scan(0), limited) {
        assert_eq!(r, Err(Failure::Refused(Refusal::Ir(TranslateError::UnsupportedSort))));
    }
}

#[test]
fn union_all_and_union_part_under_bags_and_meet_under_sets() {
    let a = project(scan(0), vec![col(0, "INTEGER")]);
    let all = json!({ "union": [a.clone(), a.clone()] });
    let distinct = json!({ "distinct": all.clone() });
    let [bags, sets] = both(t(), all, distinct);
    assert!(matches!(bags, Ok(Outcome::Different { exact: true, .. })), "{bags:?}");
    assert_eq!(sets, Ok(Outcome::Equivalent));
}

#[test]
fn a_key_makes_the_in_to_join_rewrite_a_proof_under_sets() {
    // users(id, team_id), teams(id PRIMARY KEY, plan): the README's quick start.
    let schemas = vec![
        table("users", &["INTEGER", "INTEGER"], &[true, true], &[]),
        table("teams", &["INTEGER", "INTEGER"], &[false, true], &[&[0]]),
    ];
    // Inside the subquery the columns start after the enclosing row's two: teams.id is 2, plan 3.
    let plan_two = filter(scan(1), pred("=", vec![col(3, "INTEGER"), lit("2", "INTEGER")]));
    let subquery = json!({ "operator": "IN", "type": "BOOLEAN", "operand": [col(1, "INTEGER")],
                           "query": project(plan_two, vec![col(2, "INTEGER")]) });
    let a = project(filter(scan(0), subquery), vec![col(0, "INTEGER")]);
    let on = pred("=", vec![col(2, "INTEGER"), col(1, "INTEGER")]);
    let joined = filter(join(scan(0), scan(1), "INNER", on), pred("=", vec![col(3, "INTEGER"), lit("2", "INTEGER")]));
    let b = project(joined, vec![col(0, "INTEGER")]);
    assert_eq!(run(Semantics::Sets, schemas.clone(), a.clone(), b.clone()), Ok(Outcome::Equivalent));
    // Without the key the rewrite is wrong under bag semantics -- two teams with one id repeat a
    // user -- and the model says so; under set semantics the repetition vanishes, and it holds.
    let keyless = vec![schemas[0].clone(), table("teams", &["INTEGER", "INTEGER"], &[false, true], &[])];
    match run(Semantics::Bags, keyless, a, b) {
        Ok(Outcome::Different { exact: true, .. }) | Ok(Outcome::Unknown(_)) => {}
        other => panic!("{other:?}"),
    }
}

#[test]
fn count_star_over_a_group_is_proved_against_a_renaming_and_refuted_against_count_of_a_nullable() {
    let star = group(scan(0), vec![col(1, "VARCHAR")], vec![agg("COUNT", "INTEGER", vec![])]);
    let of_a = group(scan(0), vec![col(1, "VARCHAR")], vec![agg("COUNT", "INTEGER", vec![col(0, "INTEGER")])]);
    // The same aggregate over an ordered source: one term, since the order is erased.
    let sorted = json!({ "sort": { "source": scan(0), "collation": [[0, "INTEGER", "ASCENDING NULLS LAST"]] } });
    let through = group(sorted, vec![col(1, "VARCHAR")], vec![agg("COUNT", "INTEGER", vec![])]);
    assert_eq!(run(Semantics::Bags, t(), star.clone(), through), Ok(Outcome::Equivalent));
    // COUNT(*) against COUNT(a) differ on a row with a null `a`: a model says so when the bags
    // solver finds one within the budget; the fold reasoning behind `table.aggr` may not.
    match run(Semantics::Bags, t(), star, of_a) {
        Ok(Outcome::Different { model, exact: true }) => {
            assert!(model.tables[0].rows.iter().any(|(cells, _)| cells[0].is_none()), "{}", model.summary());
        }
        Ok(Outcome::Unknown(_)) => {}
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_uninterpreted_function_proves_but_only_offers_a_candidate_model() {
    let f = |c: Value| call("q_conv_integer_varchar", "VARCHAR", vec![c]);
    let a = project(scan(0), vec![f(col(0, "INTEGER"))]);
    // The same call over `5 + 0` and over `5`: a proof through the uninterpreted symbol, once the
    // argument is rewritten.
    let five_plus_zero = call("+", "INTEGER", vec![lit("5", "INTEGER"), lit("0", "INTEGER")]);
    let a5 = project(scan(0), vec![f(lit("5", "INTEGER"))]);
    assert_eq!(run(Semantics::Bags, t(), a5, project(scan(0), vec![f(five_plus_zero)])), Ok(Outcome::Equivalent));
    let b = project(scan(0), vec![col(1, "VARCHAR")]);
    match run(Semantics::Bags, t(), a, b) {
        Ok(Outcome::Different { exact: false, .. }) => {}
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_date_literal_is_the_day_it_names() {
    // `s(d DATE)`, and a literal read as a DATE, which the frontend spells as the conversion of its
    // text. An ISO literal is the day it names, so the next day is one more, two spellings of one
    // day are equal, and a pair that differs on a day has an exact model.
    let s = vec![table("s", &["DATE"], &[true], &[])];
    let day = |text: &str| call("q_conv_varchar_date", "DATE", vec![lit(text, "VARCHAR")]);
    let on = |op: &str, text: &str| filter(scan(0), pred(op, vec![col(0, "DATE"), day(text)]));
    assert_eq!(run(Semantics::Bags, s.clone(), on(">=", "2019-07-01"), on(">", "2019-06-30")), Ok(Outcome::Equivalent));
    assert_eq!(run(Semantics::Bags, s.clone(), on("=", "2019-7-5"), on("=", "2019-07-05")), Ok(Outcome::Equivalent));
    assert!(matches!(
        run(Semantics::Bags, s.clone(), on("=", "2019-07-05"), on("=", "2019-07-06")),
        Ok(Outcome::Different { exact: true, .. })
    ));
    // An ISO literal that names no day is one Postgres refuses, so the query does not run, and the
    // pair is refused: there is no year 0.
    match run(Semantics::Bags, s.clone(), on(">", "0000-12-31"), on(">=", "0001-01-01")) {
        Err(Failure::Refused(Refusal::Unsupported(m))) => assert!(m.contains("'0000-12-31'"), "{m}"),
        other => panic!("{other:?}"),
    }
    // Text in any other form stays the uninterpreted conversion: no proof, and no exact model.
    match run(Semantics::Bags, s, on("=", "July 5, 2019"), on("=", "2019-07-05")) {
        Ok(Outcome::Different { exact: false, .. }) | Ok(Outcome::Unknown(_)) => {}
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_date_is_never_equal_to_a_number() {
    // `SELECT DATE '1970-01-02' FROM t` against `SELECT 1 FROM t`: the day is the integer 1, and a
    // DATE and an INTEGER share the sort Int, but Postgres returns a date and an integer, so the
    // two are incomparable, not proved. Likewise against `1.0`, and a DATE column against a TIME
    // or a TIMESTAMP one, each of which counts in its own unit.
    let day = |text: &str| call("q_conv_varchar_date", "DATE", vec![lit(text, "VARCHAR")]);
    let date = project(scan(0), vec![day("1970-01-02")]);
    for other in [lit("1", "INTEGER"), lit("1.0", "REAL")] {
        match run(Semantics::Bags, t(), date.clone(), project(scan(0), vec![other])) {
            Ok(Outcome::Incomparable(note)) => assert!(note.contains("differ in type: DATE against"), "{note}"),
            other => panic!("{other:?}"),
        }
    }
    let s = vec![table("s", &["DATE", "TIME", "TIMESTAMP", "INTEGER"], &[true; 4], &[])];
    for (i, ty) in [(1, "TIME"), (2, "TIMESTAMP"), (3, "INTEGER")] {
        let a = project(scan(0), vec![col(0, "DATE")]);
        let b = project(scan(0), vec![col(i, ty)]);
        assert!(matches!(run(Semantics::Bags, s.clone(), a, b), Ok(Outcome::Incomparable(_))), "DATE against {ty}");
    }
    // The bounded search says so too, before any size is tried.
    let input = Input::parse(&json!({ "schemas": t(), "queries": [date, project(scan(0), vec![lit("1", "INTEGER")])] }))
        .expect("well-formed");
    let bounded = Options { bound: Some(2), ..opts(Semantics::Bags) };
    assert!(matches!(solo(|| check_bounded(&input, &bounded)), Ok(Bounded::Incomparable(_))));
    // A column NULL in every row is the NULL of any type: a NULL date and a NULL integer are one
    // cell, as before.
    let null_date = project(scan(0), vec![lit("NULL", "DATE")]);
    let null_int = project(scan(0), vec![lit("NULL", "INTEGER")]);
    match run(Semantics::Bags, t(), null_date, null_int) {
        Ok(Outcome::Equivalent) => {}
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_date_the_plan_types_varbinary_is_still_a_date() {
    // A plan may type `COALESCE` and `NULLIF` VARBINARY (the frontend's did over dates before #378,
    // and still do over times), and the encoding gives them their operands' sort: over dates
    // `Int`. `SELECT COALESCE(DATE '1970-01-02', DATE '1970-01-03') FROM
    // t` against `SELECT 1 FROM t` is a date against an integer all the same, under both semantics,
    // and so is a NULLIF of dates against one of integers.
    let day = |text: &str| call("q_conv_varchar_date", "DATE", vec![lit(text, "VARCHAR")]);
    let coalesce = |args: Vec<Value>| call("COALESCE", "VARBINARY", args);
    let one = project(scan(0), vec![lit("1", "INTEGER")]);
    for r in both(t(), project(scan(0), vec![coalesce(vec![day("1970-01-02"), day("1970-01-03")])]), one.clone()) {
        match r {
            Ok(Outcome::Incomparable(note)) => assert!(note.contains("DATE against INTEGER"), "{note}"),
            other => panic!("{other:?}"),
        }
    }
    let nullif = |a: Value, b: Value, ty: &str| project(scan(0), vec![call("NULLIF", ty, vec![a, b])]);
    let dates = nullif(day("1970-01-02"), day("1970-01-03"), "VARBINARY");
    let ints = nullif(lit("1", "INTEGER"), lit("2", "INTEGER"), "INTEGER");
    assert!(matches!(run(Semantics::Bags, t(), dates, ints), Ok(Outcome::Incomparable(_))));
    // Inside one query: a timestamp and a day compared through two VARBINARY nodes, with no
    // conversion between them, would read `1 < ts < 2` over Int, which nothing satisfies, and prove
    // the filter empty. Postgres keeps the row `ts = '1970-01-02 12:00:00'`. Refused.
    let s = vec![table("s", &["INTEGER", "TIMESTAMP"], &[true, true], &[])];
    let ts = coalesce(vec![col(1, "TIMESTAMP")]);
    let between = pred(
        "AND",
        vec![
            pred(">", vec![ts.clone(), coalesce(vec![day("1970-01-02")])]),
            pred("<", vec![ts, coalesce(vec![day("1970-01-03")])]),
        ],
    );
    let a = project(filter(scan(0), between), vec![col(0, "INTEGER")]);
    let none = project(filter(scan(0), lit("false", "BOOLEAN")), vec![col(0, "INTEGER")]);
    for r in both(s.clone(), a, none) {
        match r {
            Err(Failure::Refused(Refusal::Unsupported(m))) => {
                assert!(m.contains("a TIMESTAMP the plan types VARBINARY and a DATE the plan types VARBINARY"), "{m}")
            }
            other => panic!("{other:?}"),
        }
    }
    // A COALESCE of a date and a timestamp would take a day and a microsecond for one unit.
    let d = vec![table("d", &["DATE", "TIMESTAMP"], &[true, true], &[])];
    let mixed = project(scan(0), vec![coalesce(vec![col(0, "DATE"), col(1, "TIMESTAMP")])]);
    assert!(matches!(
        run(Semantics::Bags, d.clone(), mixed, project(scan(0), vec![col(1, "TIMESTAMP")])),
        Err(Failure::Refused(Refusal::Unsupported(_)))
    ));
    // A COALESCE of dates is a date: `COALESCE(d, d)` is `d`, proved where the IR's types alone
    // would have called them incomparable.
    let same = project(scan(0), vec![coalesce(vec![col(0, "DATE"), col(0, "DATE")])]);
    for r in both(d, same, project(scan(0), vec![col(0, "DATE")])) {
        assert_eq!(r, Ok(Outcome::Equivalent));
    }
}

/// Issue #379. The test of the values' types is about what the encoder computes. Arithmetic is the
/// operators and the frontend's functions over INTEGER and REAL, and a plan that states a day as a
/// number some other way is refused.
#[test]
fn only_what_the_encoder_computes_is_arithmetic() {
    let d = vec![table("d", &["DATE", "DATE", "INTEGER"], &[true; 3], &[])];
    let holds = || lit("true", "BOOLEAN");
    // `GREATEST(d, d2) - d` as the frontend wrote it before #378: an opaque call, and a difference
    // named after its operand types and typed VARBINARY. That is a function the encoder does not
    // interpret, not arithmetic over a hidden date, so the query against itself under a filter that
    // holds is proved. It was refused.
    let greatest = call("GREATEST", "VARBINARY", vec![col(0, "DATE"), col(1, "DATE")]);
    let diff = call("q_arith_sub_varbinary_date", "VARBINARY", vec![greatest, col(0, "DATE")]);
    let a = project(scan(0), vec![diff.clone()]);
    let b = project(filter(scan(0), holds()), vec![diff]);
    for r in both(d.clone(), a, b) {
        assert_eq!(r, Ok(Outcome::Equivalent));
    }
    // Three shapes the frontend never writes. The encoder would read each as a day counted in
    // another unit, and prove it equal to `1` or `1.0`.
    let day = || call("q_conv_varchar_date", "DATE", vec![lit("1970-01-02", "VARCHAR")]);
    let refused = |q: Value, other: Value, what: &str| match run(Semantics::Bags, d.clone(), q, other) {
        Err(Failure::Refused(Refusal::Unsupported(m))) => assert!(m.contains(what), "{m}"),
        other => panic!("{what}: {other:?}"),
    };
    let one = || project(scan(0), vec![lit("1", "INTEGER")]);
    // A column reference that states INTEGER over a DATE column: the encoder reads the column.
    refused(
        project(scan(0), vec![col(0, "INTEGER")]),
        project(scan(0), vec![col(2, "INTEGER")]),
        "a column the plan states INTEGER where it is DATE",
    );
    // A CAST of a date to REAL, where the frontend writes a conversion it names.
    refused(
        project(scan(0), vec![call("CAST", "REAL", vec![day()])]),
        project(scan(0), vec![lit("1.0", "REAL")]),
        "`CAST` of a DATE to REAL",
    );
    // A unary `+` and a sum over a date, where the frontend writes `q_arith_add_date_integer`.
    refused(project(scan(0), vec![call("+", "INTEGER", vec![day()])]), one(), "`+` over a DATE");
    let sum = call("+", "INTEGER", vec![col(0, "DATE"), lit("1", "INTEGER")]);
    refused(project(scan(0), vec![sum]), one(), "`+` over a DATE");
    let named = call("q_arith_add_integer_integer", "INTEGER", vec![col(0, "DATE"), lit("1", "INTEGER")]);
    refused(project(scan(0), vec![named]), one(), "`q_arith_add_integer_integer` over a DATE");
    // What the frontend does write passes, as an uninterpreted function of a date and an integer.
    let next = |source: Value| {
        project(source, vec![call("q_arith_add_date_integer", "DATE", vec![col(0, "DATE"), lit("1", "INTEGER")])])
    };
    assert_eq!(run(Semantics::Bags, d.clone(), next(scan(0)), next(filter(scan(0), holds()))), Ok(Outcome::Equivalent));
}

#[test]
fn integer_division_truncates_toward_zero() {
    // `a + 10 / 2` against `a + 5`, with the division as the frontend names it.
    let div = call("q_arith_div_integer_integer", "INTEGER", vec![lit("10", "INTEGER"), lit("2", "INTEGER")]);
    let a = project(scan(0), vec![call("+", "INTEGER", vec![col(0, "INTEGER"), div])]);
    let b = project(scan(0), vec![call("+", "INTEGER", vec![col(0, "INTEGER"), lit("5", "INTEGER")])]);
    assert_eq!(run(Semantics::Bags, t(), a, b), Ok(Outcome::Equivalent));
    // `-7 / 2` is -3 in Postgres, not -4: the pair against `-4` has a model, against `-3` none.
    let q = |n: &str| {
        let d = call("/", "INTEGER", vec![lit("-7", "INTEGER"), lit("2", "INTEGER")]);
        (project(scan(0), vec![d]), project(scan(0), vec![lit(n, "INTEGER")]))
    };
    let (d, minus3) = q("-3");
    assert_eq!(run(Semantics::Bags, t(), d, minus3), Ok(Outcome::Equivalent));
    let (d, minus4) = q("-4");
    assert!(matches!(run(Semantics::Bags, t(), d, minus4), Ok(Outcome::Different { exact: true, .. })));
}

#[test]
fn numeric_arithmetic_is_not_the_reals() {
    // `numeric` has NaN and the infinities: `NaN * 0` is NaN, and `Infinity + 1` is not above
    // `Infinity`. Read as real arithmetic, `a * 0 = 0` and `a + 1 > a` held of every non-null `a`,
    // and both were proved equal to `a IS NOT NULL` (issues #234, #280).
    let schemas = || vec![table("t", &["INTEGER", "REAL", "INTEGER"], &[false, true, true], &[&[0]])];
    let ids = |cond: Value| project(filter(scan(0), cond), vec![col(0, "INTEGER")]);
    let a = || col(1, "REAL");
    let not_null = |c: Value| pred("IS NOT NULL", vec![c]);
    let zero = || lit("0", "INTEGER");
    let times_zero = pred("=", vec![call("*", "REAL", vec![a(), zero()]), zero()]);
    let plus_one = pred(">", vec![call("+", "REAL", vec![a(), lit("1", "INTEGER")]), a()]);
    let minus_self = pred("=", vec![call("-", "REAL", vec![a(), a()]), zero()]);
    for cond in [times_zero, plus_one, minus_self] {
        match run(Semantics::Bags, schemas(), ids(cond.clone()), ids(not_null(a()))) {
            Ok(Outcome::Equivalent) => panic!("proved {cond}"),
            Ok(_) => {}
            other => panic!("{other:?}"),
        }
    }
    // A sum and a product still commute, and an expression is still itself.
    for op in ["+", "*"] {
        let gt = |x: Value, y: Value| ids(pred(">", vec![call(op, "REAL", vec![x, y]), zero()]));
        let two = || lit("2.0", "REAL");
        assert!(matches!(run(Semantics::Bags, schemas(), gt(a(), two()), gt(two(), a())), Ok(Outcome::Equivalent)), "{op}");
        assert!(matches!(run(Semantics::Bags, schemas(), gt(a(), two()), gt(a(), two())), Ok(Outcome::Equivalent)), "{op}");
    }
    // Integers have no such values: their arithmetic is cvc5's.
    let n = || col(2, "INTEGER");
    let int_times_zero = pred("=", vec![call("*", "INTEGER", vec![n(), zero()]), zero()]);
    assert!(matches!(run(Semantics::Bags, schemas(), ids(int_times_zero), ids(not_null(n()))), Ok(Outcome::Equivalent)));
}

#[test]
fn rows_of_different_shapes_are_incomparable_not_refuted() {
    let one = project(scan(0), vec![col(0, "INTEGER")]);
    let two = project(scan(0), vec![col(0, "INTEGER"), col(1, "VARCHAR")]);
    match run(Semantics::Bags, t(), one.clone(), two) {
        Ok(Outcome::Incomparable(note)) => assert!(note.contains("1 and 2 columns"), "{note}"),
        other => panic!("{other:?}"),
    }
    // An integer column against a real one is compared numerically, so the pair is checked rather
    // than left incomparable; whether cvc5 then proves it is its own affair.
    let sum_int = group(scan(0), vec![], vec![agg("SUM", "INTEGER", vec![col(0, "INTEGER")])]);
    let sum_real = group(scan(0), vec![], vec![agg("SUM", "REAL", vec![col(0, "INTEGER")])]);
    match run(Semantics::Bags, t(), sum_int, sum_real) {
        Ok(Outcome::Equivalent) | Ok(Outcome::Unknown(_)) => {}
        other => panic!("{other:?}"),
    }
    let _ = one;
}

#[test]
fn a_correlated_subquery_is_encoded() {
    // the inner query reads the outer row's column 0 as column 2 of its scope: encoded, its filter
    // reading the enclosing lambda's variable, and not refused
    let inner = filter(scan(0), pred("=", vec![col(2, "INTEGER"), col(0, "INTEGER")]));
    let exists = json!({ "operator": "EXISTS", "type": "BOOLEAN", "operand": [], "query": inner });
    for r in both(t(), filter(scan(0), exists), scan(0)) {
        assert!(!matches!(r, Err(Failure::Refused(_))), "{r:?}");
    }
}

#[test]
fn the_smt2_text_names_the_table_and_the_option() {
    let input = Input::parse(&json!({ "schemas": t(), "queries": [scan(0), scan(0)] })).unwrap();
    let options = Options { cvc5_options: vec![("dag-thresh".into(), "0".into())], ..opts(Semantics::Bags) };
    let text = solo(|| smt2(&input, &options)).unwrap();
    assert!(text.contains("(set-option :dag-thresh 0)"), "{text}");
    assert!(text.contains("(declare-const t (Bag (Tuple (Nullable Int) (Nullable String))))"), "{text}");
    assert!(text.trim_end().ends_with("(get-model)"), "{text}");
}

#[test]
fn a_string_literal_beyond_ascii_is_one_string() {
    // `c = 'é'` against `c = 'é' AND c = 'é'`: the literal is one character, written as an escape
    // for cvc5, and the two filters are one.
    let schemas = vec![table("s", &["VARCHAR"], &[true], &[])];
    let e = || pred("=", vec![col(0, "VARCHAR"), lit("é", "VARCHAR")]);
    let a = filter(scan(0), e());
    let b = filter(scan(0), pred("AND", vec![e(), e()]));
    for r in both(schemas, a, b) {
        assert!(matches!(r, Ok(Outcome::Equivalent)), "{r:?}");
    }
}

/// `ORDER BY a LIMIT limit` (and `OFFSET offset`) over `source`, `a` its column 0.
fn page(source: Value, limit: Value, offset: Option<Value>) -> Value {
    let mut sort = json!({ "source": source, "collation": [[0, "INTEGER", "ASCENDING NULLS LAST"]], "limit": limit });
    if let Some(offset) = offset {
        sort["offset"] = offset;
    }
    json!({ "sort": sort })
}

fn param(n: u32) -> Value {
    call(&format!("QP{n}"), "INTEGER", vec![lit("0", "INTEGER")])
}

#[test]
fn the_same_row_slice_of_sources_proved_equal_is_one_table() {
    // `t(a, b)` has no key, so `ORDER BY a` leaves rows tied, and the count is a parameter: a
    // slice with no term. The same slice on both sides, over one source written two ways.
    let above = filter(scan(0), pred(">", vec![col(0, "INTEGER"), lit("1", "INTEGER")]));
    let below = filter(scan(0), pred("<", vec![lit("1", "INTEGER"), col(0, "INTEGER")]));
    for limit in [param(1), lit("2", "INTEGER")] {
        let (l, r) = (page(above.clone(), limit.clone(), None), page(below.clone(), limit.clone(), None));
        assert_eq!(run(Semantics::Bags, t(), l.clone(), r.clone()), Ok(Outcome::Equivalent), "{limit}");
        // What is computed over the two slices is computed over the one table.
        let ids = |q: Value| project(q, vec![col(0, "INTEGER")]);
        assert_eq!(run(Semantics::Bags, t(), ids(l.clone()), ids(r.clone())), Ok(Outcome::Equivalent), "{limit}");
        // Two sources that return the same set of rows need not slice alike.
        assert_eq!(
            run(Semantics::Sets, t(), l, r),
            Err(Failure::Refused(Refusal::Ir(TranslateError::UnsupportedSort))),
            "{limit}"
        );
    }
}

#[test]
fn a_row_slice_with_no_partner_is_refused_as_it_was() {
    let refused = Err(Failure::Refused(Refusal::Ir(TranslateError::UnsupportedSort)));
    let all = filter(scan(0), lit("true", "BOOLEAN"));
    let some = filter(scan(0), pred(">", vec![col(0, "INTEGER"), lit("1", "INTEGER")]));
    // On one side only.
    assert_eq!(run(Semantics::Bags, t(), page(scan(0), param(1), None), scan(0)), refused);
    // Two counts, two orders, or a count against a count and an `OFFSET`.
    assert_eq!(run(Semantics::Bags, t(), page(scan(0), param(1), None), page(all.clone(), param(2), None)), refused);
    let by_b = json!([[1, "VARCHAR", "ASCENDING NULLS LAST"]]);
    let by_b = json!({ "sort": { "source": all.clone(), "collation": by_b, "limit": param(1) } });
    assert_eq!(run(Semantics::Bags, t(), page(scan(0), param(1), None), by_b), refused);
    assert_eq!(run(Semantics::Bags, t(), page(scan(0), param(1), None), page(all, param(1), Some(param(2)))), refused);
    // Sources cvc5 does not prove equal, which they are not.
    assert_eq!(run(Semantics::Bags, t(), page(scan(0), param(1), None), page(some, param(1), None)), refused);
}

/// An asker that answers here, with cvc5, and notes the paths it is handed. Each must lead from
/// `root` to the very pair that comes with it, and the pair is checked at that path, so that the
/// slices of its own sources come back here under a longer one.
fn asker<'a>(
    root: &'a Input,
    o: &'a Options,
    asked: &'a RefCell<Vec<Vec<(usize, usize)>>>,
) -> impl Fn(&[(usize, usize)], &Input, u64) -> bool + 'a {
    move |path: &[(usize, usize)], sources: &Input, ms: u64| {
        asked.borrow_mut().push(path.to_vec());
        assert_eq!(sources_at(root, o, path).as_ref(), Some(sources), "{path:?}");
        assert!((1..=5_000).contains(&ms), "{ms}");
        let within = Options { timeout_ms: Some(ms), ..o.clone() };
        matches!(check_asking(sources, &within, path, Some(&asker(root, o, asked))), Ok(Outcome::Equivalent))
    }
}

#[test]
fn the_sources_of_a_row_slice_are_asked_about_where_the_caller_says() {
    let above = filter(scan(0), pred(">", vec![col(0, "INTEGER"), lit("1", "INTEGER")]));
    let below = filter(scan(0), pred("<", vec![lit("1", "INTEGER"), col(0, "INTEGER")]));
    let pair = |l: Value, r: Value| Input::parse(&json!({ "schemas": t(), "queries": [l, r] })).expect("well-formed");
    let o = opts(Semantics::Bags);
    let refused = Err(Failure::Refused(Refusal::Ir(TranslateError::UnsupportedSort)));

    // One slice a side, of one source written two ways: the two sources are at `0,0`.
    let one = pair(page(above.clone(), param(1), None), page(below.clone(), param(1), None));
    let asked = RefCell::new(Vec::new());
    assert_eq!(solo(|| check_asking(&one, &o, &[], Some(&asker(&one, &o, &asked)))), Ok(Outcome::Equivalent));
    assert_eq!(asked.take(), [vec![(0, 0)]]);
    // What the asker says is taken as it is: sources it does not vouch for leave two slices with
    // no term, as sources cvc5 does not prove equal do.
    assert_eq!(solo(|| check_asking(&one, &o, &[], Some(&|_, _, _| false))), refused);
    // A path names two slices or nothing.
    assert_eq!(sources_at(&one, &o, &[]), Some(one.clone()));
    assert_eq!(sources_at(&one, &o, &[(1, 0)]), None);
    assert_eq!(sources_at(&one, &o, &[(0, 0), (0, 0)]), None);

    // A slice of a slice: the sources of the outer two are the inner two, whose own sources are
    // asked about under the longer path.
    let inner = |source: &Value| page(source.clone(), param(1), None);
    let two = pair(page(inner(&above), param(2), None), page(inner(&below), param(2), None));
    assert_eq!(solo(|| check_asking(&two, &o, &[], Some(&asker(&two, &o, &asked)))), Ok(Outcome::Equivalent));
    assert_eq!(asked.take(), [vec![(0, 0)], vec![(0, 0), (0, 0)]]);
    // Asked in this thread, the answer is the same, and nobody is asked.
    assert_eq!(solo(|| check(&two, &o)), Ok(Outcome::Equivalent));
    assert_eq!(solo(|| check_asking(&two, &o, &[], None)), Ok(Outcome::Equivalent));
    assert_eq!(asked.take(), Vec::<Vec<(usize, usize)>>::new());
}

#[test]
fn a_model_over_the_table_of_a_row_slice_is_a_candidate() {
    // The same slice on both sides, and a filter over it on one: cvc5 tells them apart with rows
    // of the table that stands for the slice, which the slice may not return.
    let slice = || page(scan(0), lit("2", "INTEGER"), None);
    let positive = filter(slice(), pred(">", vec![col(0, "INTEGER"), lit("0", "INTEGER")]));
    match run(Semantics::Bags, t(), slice(), positive) {
        Ok(Outcome::Different { exact: false, model }) => {
            assert!(model.left_out.iter().any(|what| what.contains("row slice")), "{:?}", model.left_out);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_row_slice_by_a_parameter_has_a_term_where_no_two_rows_tie() {
    // `k` is a key, so `ORDER BY k` places every row. `LIMIT $1` against `LIMIT $1 OFFSET 0`:
    // two slices, no partner (one has an `OFFSET`), and the same rows.
    let keyed = || vec![table("t", &["INTEGER"], &[false], &[&[0]])];
    let limit = page(scan(0), param(1), None);
    let from_zero = page(scan(0), param(1), Some(lit("0", "INTEGER")));
    assert_eq!(run(Semantics::Bags, keyed(), limit.clone(), from_zero), Ok(Outcome::Equivalent));
    // A NULL count keeps every row, so the slice is not the empty one: a candidate at most, the
    // parameter being a symbol.
    let none = filter(scan(0), lit("false", "BOOLEAN"));
    match run(Semantics::Bags, keyed(), limit.clone(), none) {
        Ok(Outcome::Different { exact: false, .. }) => {}
        other => panic!("{other:?}"),
    }
    // A count that is no integer has none: the engine rounds it to one.
    let refused = Err(Failure::Refused(Refusal::Ir(TranslateError::UnsupportedSort)));
    let real = call("QP1", "REAL", vec![lit("0", "INTEGER")]);
    assert_eq!(run(Semantics::Bags, keyed(), page(scan(0), real, None), scan(0)), refused);
}

#[test]
fn a_row_slice_whose_bound_overflows_is_refused() {
    // `ORDER BY k LIMIT 9223372036854775807 OFFSET 1` over a key: `OFFSET + LIMIT` has no i64, and
    // a wrapped bound would keep no row, which made the slice equal to `WHERE false`.
    let keyed = vec![table("t", &["INTEGER"], &[false], &[&[0]])];
    let slice = json!({ "sort": { "source": scan(0), "collation": [[0, "INTEGER", "ASCENDING NULLS LAST"]],
                                  "offset": lit("1", "INTEGER"), "limit": lit("9223372036854775807", "INTEGER") } });
    let none = filter(scan(0), lit("false", "BOOLEAN"));
    match run(Semantics::Bags, keyed, slice, none) {
        Err(Failure::Refused(Refusal::Unsupported(what))) => assert!(what.contains("overflows"), "{what}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_character_beyond_smt_libs_alphabet_is_refused() {
    // U+30000 has no SMT-LIB escape: cvc5 keeps `\u{30000}` as nine characters, so the literal for
    // the character and the literal for that text, which differ, would be one string.
    let schemas = vec![table("s", &["VARCHAR"], &[true], &[])];
    let eq = |s: &str| filter(scan(0), pred("=", vec![col(0, "VARCHAR"), lit(s, "VARCHAR")]));
    for r in both(schemas, eq("\u{30000}"), eq("\\u{30000}")) {
        match r {
            Err(Failure::Refused(Refusal::Unsupported(what))) => assert!(what.contains("U+30000"), "{what}"),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_character_near_the_end_of_smt_libs_alphabet_is_refused() {
    // cvc5's strings end at U+2FFFF and PostgreSQL's do not: `s >= U+2FFFF` and `s LIKE U+2FFFF%`
    // under `C` were proved one predicate, which U+30000 tells apart, and so were two
    // one-character strings above U+2FFFE proved one string. A literal stops at U+2FA1F, where
    // the characters Unicode assigns in the plane end, 1,504 short of the alphabet's end.
    let schemas = vec![table("s", &["VARCHAR"], &[true], &[])];
    let e = |s: &str| pred("=", vec![col(0, "VARCHAR"), lit(s, "VARCHAR")]);
    let once = |s: &str| filter(scan(0), e(s));
    let twice = |s: &str| filter(scan(0), pred("AND", vec![e(s), e(s)]));
    for (c, name) in [("\u{2FFFF}", "U+2FFFF"), ("\u{2FFFE}", "U+2FFFE"), ("\u{2FA20}", "U+2FA20")] {
        for r in both(schemas.clone(), once(c), twice(c)) {
            match r {
                Err(Failure::Refused(Refusal::Unsupported(what))) => {
                    assert!(what.contains(name) && what.contains("the last 1504"), "{what}")
                }
                other => panic!("{name}: {other:?}"),
            }
        }
    }
    for r in both(schemas, once("\u{2FA1F}"), twice("\u{2FA1F}")) {
        assert!(matches!(r, Ok(Outcome::Equivalent)), "{r:?}");
    }
}

/// A `numeric` holds `NaN` and the infinities, which no real is, and their sum is not the reals':
/// `-1 + NaN` is `NaN`, above every number, where `x + y < y` of every two reals with `x < 0`. So
/// the question a proof answers folds a sum of reals by `numeric:+`, and the reals' own, asked
/// where that one is not proved, gives a model or nothing.
#[test]
fn a_sum_over_a_numeric_is_not_the_reals_in_a_proof() {
    let schemas = || vec![table("t", &["REAL", "INTEGER"], &[true, true], &[])];
    let sum = |ty: &str, source: Value| group(source, vec![], vec![agg("SUM", "REAL", vec![col(0, ty)])]);
    let values = |ty: &str, rows: &[&str]| {
        let content: Vec<Value> = rows.iter().map(|v| json!([lit(v, ty)])).collect();
        json!({ "values": { "schema": [ty], "content": content } })
    };
    // One sum over the same rows, filtered once or twice: nothing rests on what a sum is, and
    // the first question is proved.
    let positive = || pred(">", vec![col(1, "INTEGER"), lit("0", "INTEGER")]);
    let a = sum("REAL", filter(scan(0), positive()));
    let b = sum("REAL", filter(scan(0), pred("AND", vec![positive(), positive()])));
    assert_eq!(run(Semantics::Bags, schemas(), a, b), Ok(Outcome::Equivalent));
    // 1.5 + 2.5 is 4 by the reals' arithmetic, and by nothing `numeric:+` is known to have: no
    // proof, though these two numbers are finite. It is what the encoding gives up for `NaN`.
    let two = || sum("REAL", values("REAL", &["1.5", "2.5"]));
    match run(Semantics::Bags, vec![], two(), values("REAL", &["4"])) {
        Ok(Outcome::Unknown(why)) => {
            assert!(why.contains("every number summed is finite") && why.contains("asked without it"), "{why}")
        }
        other => panic!("{other:?}"),
    }
    // A model is a database of numbers, and a sum over numbers is the reals': it is exact.
    let r = run(Semantics::Bags, vec![], two(), values("REAL", &["5"]));
    assert!(matches!(r, Ok(Outcome::Different { exact: true, .. })), "{r:?}");
    // A sum of integers has no `NaN` in it, and is proved by the integers' arithmetic.
    let r = run(Semantics::Bags, vec![], sum("INTEGER", values("INTEGER", &["1", "2"])), values("REAL", &["3"]));
    assert_eq!(r, Ok(Outcome::Equivalent));
    // So it is with the integers an `AVG` sums as reals: `AVG` over 1 and 3 is `AVG` over 2 and 2,
    // which only the sums being 4 shows. Over a REAL the same two are not proved.
    let avg = |ty: &str, rows: &[&str]| group(values(ty, rows), vec![], vec![agg("AVG", "REAL", vec![col(0, ty)])]);
    assert_eq!(run(Semantics::Bags, vec![], avg("INTEGER", &["1", "3"]), avg("INTEGER", &["2", "2"])), Ok(Outcome::Equivalent));
    let r = run(Semantics::Bags, vec![], avg("REAL", &["1", "3"]), avg("REAL", &["2", "2"]));
    assert!(matches!(&r, Ok(Outcome::Unknown(why)) if why.contains("every number summed is finite")), "{r:?}");
}

#[test]
fn min_over_strings_is_the_default_collations_order_not_code_point() {
    // `MIN(b)` folds with `str_lt:default`, an uninterpreted order: under `en_US.utf8` `'a' < 'B'`,
    // under `C` `'B' < 'a'`, and no input says which the database runs. A native `b < 'x'`, which
    // the frontend emits only under `C`/`POSIX`, stays `str.<`.
    let min_b = |src: Value| group(src, vec![], vec![agg("MIN", "VARCHAR", vec![col(1, "VARCHAR")])]);
    let below_x = filter(scan(0), pred("<", vec![col(1, "VARCHAR"), lit("x", "VARCHAR")]));
    let input = Input::parse(&json!({ "schemas": t(), "queries": [min_b(scan(0)), min_b(below_x)] })).unwrap();
    let text = solo(|| smt2(&input, &opts(Semantics::Bags))).unwrap();
    assert!(text.contains("str_lt:default"), "{text}");
    assert!(text.contains("str.<"), "{text}");
    // `MIN` over `('a'), ('B')` against `'B'`, which code point order proved: no proof now.
    let values = |rows: Vec<&str>| {
        let content: Vec<Vec<Value>> = rows.iter().map(|s| vec![lit(s, "VARCHAR")]).collect();
        json!({ "values": { "schema": ["VARCHAR"], "content": content } })
    };
    let min = group(values(vec!["a", "B"]), vec![], vec![agg("MIN", "VARCHAR", vec![col(0, "VARCHAR")])]);
    for r in both(t(), min, values(vec!["B"])) {
        match r {
            Ok(Outcome::Different { exact: false, .. }) | Ok(Outcome::Unknown(_)) => {}
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_scalar_subquery_is_encoded_only_where_its_shape_bounds_it_to_one_row() {
    // `(SELECT a FROM t)` may return two rows on a database the enclosing query still runs over --
    // `COALESCE(x, (SELECT a FROM t))` evaluates it lazily -- so no constraint to one row is sound,
    // and the subquery is refused; `(SELECT COUNT(*) FROM t)` is one row by shape, and is encoded.
    // Inside the subquery the enclosing row's two columns come first: t.a is column 2 there.
    let scalar = |q: Value| json!({ "operator": "$SCALAR_QUERY", "type": "INTEGER", "operand": [], "query": q });
    let many = project(scan(0), vec![col(2, "INTEGER")]);
    let one = project(group(scan(0), vec![], vec![agg("COUNT", "INTEGER", vec![])]), vec![col(2, "INTEGER")]);
    let plain = project(scan(0), vec![col(0, "INTEGER")]);
    for r in both(t(), project(scan(0), vec![scalar(many)]), plain.clone()) {
        match r {
            Err(Failure::Refused(Refusal::Unsupported(what))) => assert!(what.contains("more than one row"), "{what}"),
            other => panic!("{other:?}"),
        }
    }
    let bounded = Input::parse(&json!({ "schemas": t(), "queries": [project(scan(0), vec![scalar(one)]), plain] })).unwrap();
    for sem in [Semantics::Bags, Semantics::Sets] {
        let text = solo(|| smt2(&bounded, &opts(sem))).unwrap();
        assert!(!text.contains("at most one row"), "{text}");
    }
}

#[test]
fn a_from_less_select_is_one_row() {
    // `SELECT 1` as the frontend lowers it: a projection over `singleton`, the one row of no
    // columns, or a closed `VALUES` row. Either is one row, under both semantics.
    let over_singleton = |v: &str| project(json!("singleton"), vec![lit(v, "INTEGER")]);
    let values = |v: &str| json!({ "values": { "schema": ["INTEGER"], "content": [[lit(v, "INTEGER")]] } });
    for r in both(vec![], over_singleton("1"), values("1")) {
        assert_eq!(r, Ok(Outcome::Equivalent));
    }
    for r in both(vec![], over_singleton("1"), over_singleton("2")) {
        assert!(matches!(r, Ok(Outcome::Different { exact: true, .. })), "{r:?}");
    }
}

#[test]
fn a_values_row_computes_its_cells_and_reads_no_row_of_its_own() {
    // `VALUES ($1, CAST($1 AS VARCHAR), ABS(-2))`: a parameter, a cast and a call, each read as
    // the value it computes.
    let param = |n: u32| call(&format!("QP{n}"), "INTEGER", vec![lit("0", "INTEGER")]);
    let row = |p: Value| {
        let cast = json!({ "operator": "CAST", "type": "VARCHAR", "operand": [p.clone()] });
        let abs = call("ABS", "INTEGER", vec![lit("-2", "INTEGER")]);
        json!({ "values": { "schema": ["INTEGER", "VARCHAR", "INTEGER"], "content": [[p, cast, abs]] } })
    };
    for r in both(vec![], row(param(1)), row(param(1))) {
        assert_eq!(r, Ok(Outcome::Equivalent));
    }
    // Another parameter may take another value, but the carriers are uninterpreted: a candidate
    // model at most, never an exact one.
    for r in both(vec![], row(param(1)), row(param(2))) {
        assert!(matches!(r, Ok(Outcome::Different { exact: false, .. }) | Ok(Outcome::Unknown(_))), "{r:?}");
    }
    // A cell that reads a column at or above its scope's base reads a row that is not there.
    let reads = json!({ "values": { "schema": ["INTEGER"], "content": [[col(0, "INTEGER")]] } });
    let one = json!({ "values": { "schema": ["INTEGER"], "content": [[lit("1", "INTEGER")]] } });
    for r in both(t(), reads, one) {
        match r {
            Err(Failure::Refused(Refusal::Ir(TranslateError::MalformedShape(what)))) => {
                assert!(what.contains("column 0"), "{what}")
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn only_an_enforced_key_constrains_a_table() {
    // `UNIQUE (a)` over a nullable `a` admits two rows holding NULL in it, so it constrains
    // nothing: `SELECT DISTINCT a` and `SELECT a` differ on such a table. Over `a NOT NULL` the
    // key is enforced and the two are one query.
    let a = project(scan(0), vec![col(0, "INTEGER")]);
    let distinct = json!({ "distinct": a.clone() });
    let nullable = vec![table("t", &["INTEGER"], &[true], &[&[0]])];
    assert!(
        matches!(run(Semantics::Bags, nullable, a.clone(), distinct.clone()), Ok(Outcome::Different { exact: true, .. })),
        "a nullable unique key must not make the projection distinct"
    );
    let not_null = vec![table("t", &["INTEGER"], &[false], &[&[0]])];
    assert_eq!(run(Semantics::Bags, not_null, a, distinct), Ok(Outcome::Equivalent));
}

#[test]
fn negating_an_opaque_value_is_refused_like_any_arithmetic_on_one() {
    // `-power(-a, -1)` as the frontend lowers it: `POWER` is opaque, a VARBINARY carrier, and the
    // minus over it is arithmetic on a sort with no arithmetic. Refused, not a cvc5 error.
    let schemas = vec![table("t", &["INTEGER"], &[true], &[])];
    let opaque = call("q_exact_varbinary", "VARBINARY", vec![lit("POWER", "VARCHAR"), col(0, "INTEGER")]);
    let negated = project(scan(0), vec![call("-", "VARBINARY", vec![opaque.clone()])]);
    for r in both(schemas.clone(), negated, project(scan(0), vec![opaque.clone()])) {
        match r {
            Err(Failure::Refused(Refusal::Unsupported(what))) => assert!(what.contains("unary `-`"), "{what}"),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_sum_over_a_sort_with_no_addition_is_refused_like_any_arithmetic_on_one() {
    // Issue #418. `sum(i)` over an interval, and `sum(abs(n))`, whose `ABS` the frontend carries
    // as VARBINARY: a sum adds, and cvc5 has no addition for either sort. Refused, as the minus
    // above is, where cvc5 was handed the term and answered "expecting an arithmetic subterm".
    // `AVG` sums through the same step.
    let one = |a: Value, b: Value| pred("=", vec![a, b]);
    let side = |ty: &str, item: Value, op: &str, flipped: bool| {
        let (g, k) = (col(1, "INTEGER"), lit("1", "INTEGER"));
        let kept = filter(scan(0), if flipped { one(k, g) } else { one(g, k) });
        group(project(kept, vec![item]), vec![], vec![agg(op, ty, vec![col(0, ty)])])
    };
    let interval = vec![table("t", &["INTERVAL", "INTEGER"], &[true, true], &[])];
    let real = vec![table("t", &["REAL", "INTEGER"], &[true, true], &[])];
    let abs = call("ABS", "VARBINARY", vec![col(0, "REAL")]);
    for (schemas, ty, item, op) in [
        (&interval, "INTERVAL", col(0, "INTERVAL"), "SUM"),
        (&real, "VARBINARY", abs.clone(), "SUM"),
        (&real, "VARBINARY", abs.clone(), "AVG"),
    ] {
        for r in both(schemas.clone(), side(ty, item.clone(), op, false), side(ty, item.clone(), op, true)) {
            match r {
                Err(Failure::Refused(Refusal::Unsupported(what))) => {
                    assert!(what.contains("SUM over values of sort"), "{op} over {ty}: {what}")
                }
                other => panic!("{op} over {ty}: {other:?}"),
            }
        }
    }
    // A sum of numbers is a sum as before.
    let integer = vec![table("t", &["INTEGER", "INTEGER"], &[true, true], &[])];
    for (schemas, ty) in [(&integer, "INTEGER"), (&real, "REAL")] {
        let (a, b) = (side(ty, col(0, ty), "SUM", false), side(ty, col(0, ty), "SUM", true));
        assert_eq!(run(Semantics::Bags, schemas.clone(), a, b), Ok(Outcome::Equivalent), "SUM over {ty}");
    }
}

#[test]
fn a_model_that_fails_the_assertions_is_an_unknown_and_not_the_end_of_the_process() {
    // Issue #419. `MIN(DISTINCT s)` against `MIN(s)` over a string column: with two rows in the
    // table, cvc5 at the pinned commit answers `sat` with a model in which the two sides are
    // equal. Its own `check-models` reported that by an internal error that ended the process,
    // so the test binary would have died here. The encoder asks cvc5 for the value of what it
    // asserted, and the answer is that cvc5 does not know. (If a later cvc5 no longer gives that
    // model, the second assertion below is the one to revisit, not the mechanism.)
    let min = |distinct: bool| {
        let mut f = agg("MIN", "VARCHAR", vec![col(0, "VARCHAR")]);
        f["distinct"] = json!(distinct);
        group(project(scan(0), vec![col(0, "VARCHAR")]), vec![], vec![f])
    };
    let schemas = vec![table("t", &["VARCHAR"], &[true], &[])];
    let input = Input::parse(&json!({ "schemas": schemas, "queries": [min(true), min(false)] })).expect("well-formed");
    let bounded = |rows: u32, check_models: bool| {
        solo(|| check_bounded(&input, &Options { bound: Some(rows), check_models, ..opts(Semantics::Bags) }))
    };
    assert_eq!(bounded(1, true), Ok(Bounded::NoModel { rows: 1 }));
    match bounded(2, true) {
        Ok(Bounded::Unknown { why, checked }) => {
            assert_eq!(why, "cvc5's model does not satisfy the problem: the two queries differ");
            assert_eq!(checked, Some(1));
        }
        other => panic!("{other:?}"),
    }
    // Unchecked, that model is handed on. It is a candidate and no more, under the uninterpreted
    // order of strings, so nothing was claimed from it either way.
    match bounded(2, false) {
        Ok(Bounded::Different { exact, rows, .. }) => assert!(!exact && rows == 2),
        other => panic!("{other:?}"),
    }
    // A model that does satisfy them is reported as it was, checked or not.
    let kept = project(filter(scan(0), pred("=", vec![col(0, "INTEGER"), lit("1", "INTEGER")])), vec![col(0, "INTEGER")]);
    for check_models in [true, false] {
        let o = Options { check_models, ..opts(Semantics::Bags) };
        let input = Input::parse(&json!({ "schemas": t(), "queries": [kept.clone(), project(scan(0), vec![col(0, "INTEGER")])] }))
            .expect("well-formed");
        assert!(matches!(solo(|| check(&input, &o)), Ok(Outcome::Different { exact: true, .. })));
    }
}

#[test]
fn a_check_is_asserted_as_the_rows_it_rejects() {
    // `t(id, a)` with `CHECK (a > 0)`, which the frontend writes as the condition no row meets,
    // `a <= 0` (`Schema::violations`)
    let le0 = pred("<=", vec![col(1, "INTEGER"), lit("0", "INTEGER")]);
    let with_check = |nullable_a: bool| {
        let mut s = table("t", &["INTEGER", "INTEGER"], &[false, nullable_a], &[&[0]]);
        s["violations"] = json!([le0]);
        vec![s]
    };
    let all = project(scan(0), vec![col(0, "INTEGER")]);
    let positive =
        project(filter(scan(0), pred(">", vec![col(1, "INTEGER"), lit("0", "INTEGER")])), vec![col(0, "INTEGER")]);
    for sem in [Semantics::Bags, Semantics::Sets] {
        assert_eq!(run(sem, with_check(false), positive.clone(), all.clone()), Ok(Outcome::Equivalent), "{sem:?}");
    }
    // Without it, a row with `a = 0` tells the two apart.
    let plain = vec![table("t", &["INTEGER", "INTEGER"], &[false, false], &[&[0]])];
    assert!(matches!(run(Semantics::Bags, plain, positive.clone(), all.clone()), Ok(Outcome::Different { exact: true, .. })));
    // The CHECK passes a NULL `a`, and so does the condition: a row with one tells them apart.
    match run(Semantics::Bags, with_check(true), positive, all) {
        Ok(Outcome::Different { model, exact: true }) => assert!(model.summary().contains("NULL"), "{}", model.summary()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_check_that_would_read_a_day_as_a_microsecond_is_left_out() {
    // `CHECK (COALESCE(ts) <= COALESCE(DATE '1970-01-02'))`, whose violation the frontend writes
    // over two VARBINARY nodes with no conversion between them: asserted, it would read `ts <= 1`,
    // a microsecond for a day. Left out, as a CHECK the encoding cannot read is; `CHECK (a > 0)`
    // beside it is asserted.
    let day = call("q_conv_varchar_date", "DATE", vec![lit("1970-01-02", "VARCHAR")]);
    let coalesce = |e: Value| call("COALESCE", "VARBINARY", vec![e]);
    let mut s = table("t", &["INTEGER", "TIMESTAMP"], &[false, true], &[&[0]]);
    s["violations"] = json!([
        pred(">", vec![coalesce(col(1, "TIMESTAMP")), coalesce(day)]),
        pred("<=", vec![col(0, "INTEGER"), lit("0", "INTEGER")]),
    ]);
    let all = project(scan(0), vec![col(0, "INTEGER")]);
    let input = Input::parse(&json!({ "schemas": [s], "queries": [all.clone(), all] })).unwrap();
    let text = solo(|| smt2(&input, &opts(Semantics::Bags))).unwrap();
    assert!(!text.contains("CHECK 0"), "{text}");
    assert!(text.contains("; t: CHECK 1: no row breaks it"), "{text}");
}

/// A bounded table keeps its CHECKs and references, as an unbounded one does: with `CHECK (a > 0)`,
/// `WHERE a > 0` changes nothing up to the bound, and with `c.a` referencing `p`, the join keeps
/// every row of `c`. Without them, one row tells the queries apart.
#[test]
fn a_bounded_table_keeps_its_checks_and_references() {
    let row_t = || table("t", &["INTEGER", "INTEGER"], &[false, false], &[&[0]]);
    let mut checked = row_t();
    checked["violations"] = json!([pred("<=", vec![col(1, "INTEGER"), lit("0", "INTEGER")])]);
    let all = project(scan(0), vec![col(0, "INTEGER")]);
    let positive =
        project(filter(scan(0), pred(">", vec![col(1, "INTEGER"), lit("0", "INTEGER")])), vec![col(0, "INTEGER")]);
    assert_eq!(bounded(vec![checked], positive.clone(), all.clone(), 2), Ok(Bounded::NoModel { rows: 2 }));
    assert!(matches!(bounded(vec![row_t()], positive, all, 2), Ok(Bounded::Different { exact: true, rows: 1, .. })));

    let p = table("p", &["INTEGER"], &[false], &[&[0]]);
    let row_c = || table("c", &["INTEGER", "INTEGER"], &[false, false], &[&[0]]);
    let mut c = row_c();
    c["references"] = json!([{ "columns": [1], "table": 0, "to": [0] }]);
    let joined = project(
        join(scan(1), scan(0), "INNER", pred("=", vec![col(1, "INTEGER"), col(2, "INTEGER")])),
        vec![col(0, "INTEGER")],
    );
    let all_c = project(scan(1), vec![col(0, "INTEGER")]);
    assert_eq!(bounded(vec![p.clone(), c], joined.clone(), all_c.clone(), 2), Ok(Bounded::NoModel { rows: 2 }));
    assert!(matches!(bounded(vec![p, row_c()], joined, all_c, 2), Ok(Bounded::Different { exact: true, .. })));
}

#[test]
fn a_reference_is_asserted_between_two_scanned_tables() {
    // `p(k)`, a key, and `c(id, a)` whose `a` references it (`Schema::references`)
    let tables = |nullable_a: bool| {
        let p = table("p", &["INTEGER"], &[false], &[&[0]]);
        let mut c = table("c", &["INTEGER", "INTEGER"], &[false, nullable_a], &[&[0]]);
        c["references"] = json!([{ "columns": [1], "table": 0, "to": [0] }]);
        vec![p, c]
    };
    let joined = project(
        join(scan(1), scan(0), "INNER", pred("=", vec![col(1, "INTEGER"), col(2, "INTEGER")])),
        vec![col(0, "INTEGER")],
    );
    let all = project(scan(1), vec![col(0, "INTEGER")]);
    assert_eq!(run(Semantics::Sets, tables(false), joined.clone(), all.clone()), Ok(Outcome::Equivalent));
    // Under bags the pinned cvc5 (c445480c) times out on the join, where 249a95c0 proved it in
    // 0.02 s: that one wrote a join with a keyed table as a filter, and this one learns the same as
    // lemmas beside the product. So the join is only never refuted; `NOT EXISTS` is proved.
    let joined_bags = run(Semantics::Bags, tables(false), joined.clone(), all.clone());
    assert!(matches!(joined_bags, Ok(Outcome::Equivalent | Outcome::Unknown(_))), "{joined_bags:?}");
    // `SELECT id FROM c WHERE NOT EXISTS (SELECT 1 FROM p WHERE p.k = c.a)` against no row
    let parentless = project(
        filter(
            scan(1),
            pred(
                "NOT",
                vec![json!({ "operator": "EXISTS", "type": "BOOLEAN", "operand": [], "query":
                    project(filter(scan(0), pred("=", vec![col(2, "INTEGER"), col(1, "INTEGER")])), vec![lit("1", "INTEGER")]) })],
            ),
        ),
        vec![col(0, "INTEGER")],
    );
    let none = project(filter(scan(1), lit("false", "BOOLEAN")), vec![col(0, "INTEGER")]);
    for sem in [Semantics::Bags, Semantics::Sets] {
        assert_eq!(run(sem, tables(false), parentless.clone(), none.clone()), Ok(Outcome::Equivalent), "{sem:?}");
    }
    let mut bare = tables(false);
    bare[1].as_object_mut().unwrap().remove("references");
    assert!(matches!(run(Semantics::Bags, bare, parentless, none), Ok(Outcome::Different { exact: true, .. })));
    // A NULL `a` needs no parent: the join drops that row.
    match run(Semantics::Bags, tables(true), joined.clone(), all.clone()) {
        Ok(Outcome::Different { model, exact: true }) => assert!(model.summary().contains("NULL"), "{}", model.summary()),
        other => panic!("{other:?}"),
    }
    // Without the reference, a row of `c` with no parent tells them apart.
    let mut bare = tables(false);
    bare[1].as_object_mut().unwrap().remove("references");
    assert!(matches!(run(Semantics::Bags, bare, joined, all), Ok(Outcome::Different { exact: true, .. })));
}

/// Every row of the model whose reference columns all hold a value has its parent in the model:
/// a row of the referenced table with the same values in the referenced columns.
fn parents_held(model: &Model, schemas: &[Value]) -> Result<(), String> {
    let rows = |name: &Value| {
        model.tables.iter().find(|t| name == t.name.as_str()).map(|t| t.rows.clone()).unwrap_or_default()
    };
    let indices = |v: &Value| -> Vec<usize> {
        v.as_array().unwrap().iter().map(|c| c.as_u64().unwrap() as usize).collect()
    };
    for s in schemas {
        for r in s["references"].as_array().into_iter().flatten() {
            let (cols, to) = (indices(&r["columns"]), indices(&r["to"]));
            let parent = &schemas[r["table"].as_u64().unwrap() as usize]["name"];
            for (cells, _) in rows(&s["name"]) {
                let value: Vec<&Option<String>> = cols.iter().map(|&c| &cells[c]).collect();
                if value.iter().any(|v| v.is_none()) {
                    continue;
                }
                if !rows(parent).iter().any(|(p, _)| to.iter().map(|&c| &p[c]).eq(value.iter().copied())) {
                    return Err(format!("{} row {cells:?} has no parent in {parent}: {}", s["name"], model.summary()));
                }
            }
        }
    }
    Ok(())
}

#[test]
fn a_model_holds_the_parents_its_rows_refer_to() {
    // Issue #414: `c(id, p_id NOT NULL REFERENCES p, v)`, `p(id, g_id NOT NULL REFERENCES g)`,
    // `g(id)`, and `SELECT v FROM c` against `SELECT DISTINCT v FROM c`, which read `c` alone.
    // A model of two rows of `c` refers to rows of `p`, and those to rows of `g`: the model holds
    // them, so the database it prints loads.
    let g = table("g", &["INTEGER"], &[false], &[&[0]]);
    let mut p = table("p", &["INTEGER", "INTEGER"], &[false, false], &[&[0]]);
    p["references"] = json!([{ "columns": [1], "table": 0, "to": [0] }]);
    let mut c = table("c", &["INTEGER", "INTEGER", "INTEGER"], &[false, false, true], &[&[0]]);
    c["references"] = json!([{ "columns": [1], "table": 1, "to": [0] }]);
    let schemas = vec![g, p, c];
    let v = project(scan(2), vec![col(2, "INTEGER")]);
    let distinct = json!({ "distinct": v.clone() });
    match bounded(schemas.clone(), v.clone(), distinct.clone(), 2) {
        Ok(Bounded::Different { model, exact: true, rows: 2 }) => {
            assert_eq!(model.tables[0].name, "c", "the tables read come first: {}", model.summary());
            assert!(model.tables.iter().any(|t| t.name == "g"), "{}", model.summary());
            parents_held(&model, &schemas).unwrap();
        }
        other => panic!("{other:?}"),
    }
    // Unbounded, a model holds them too, when cvc5 finds one in time: how long it takes varies
    // by machine, so running out of time is no failure here.
    match within(3_000, Semantics::Bags, schemas.clone(), v.clone(), distinct.clone()) {
        Ok(Outcome::Different { model, exact: true }) => parents_held(&model, &schemas).unwrap(),
        Ok(Outcome::Unknown(_)) => {}
        other => panic!("{other:?}"),
    }
    // Under sets `DISTINCT` changes nothing.
    assert_eq!(run(Semantics::Sets, schemas, v, distinct), Ok(Outcome::Equivalent));
}

#[test]
fn a_table_a_reference_reaches_may_be_empty_under_a_bound() {
    // `c(id, p_id REFERENCES p, v)` with `p_id` nullable, and a CHECK on `p` that every row breaks:
    // `p` is empty, and a row of `c` with a NULL `p_id` tells `SELECT v FROM c` from the same
    // `WHERE false`. One row of `c` is enough.
    let mut p = table("p", &["INTEGER", "INTEGER"], &[false, false], &[&[0]]);
    p["violations"] = json!([lit("true", "BOOLEAN")]);
    let mut c = table("c", &["INTEGER", "INTEGER", "INTEGER"], &[false, true, true], &[&[0]]);
    c["references"] = json!([{ "columns": [1], "table": 0, "to": [0] }]);
    let none = |i: usize, j: u32| project(filter(scan(i), lit("false", "BOOLEAN")), vec![col(j, "INTEGER")]);
    let v = project(scan(1), vec![col(2, "INTEGER")]);
    match bounded(vec![p, c], v, none(1, 2), 1) {
        Ok(Bounded::Different { model, exact: true, rows: 1 }) => {
            assert!(model.tables.iter().all(|t| t.name != "p"), "{}", model.summary());
            assert!(model.tables[0].rows[0].0[1].is_none(), "{}", model.summary());
        }
        other => panic!("{other:?}"),
    }
    // `g <- p <- c`, the queries reading `c` and `g`: `SELECT id FROM c WHERE NOT EXISTS
    // (SELECT 1 FROM g)` returns a row of `c` when `g` is empty, which leaves `p` empty too.
    let g = table("g", &["INTEGER"], &[false], &[&[0]]);
    let mut p = table("p", &["INTEGER", "INTEGER"], &[false, false], &[&[0]]);
    p["references"] = json!([{ "columns": [1], "table": 0, "to": [0] }]);
    let mut c = table("c", &["INTEGER", "INTEGER"], &[false, true], &[&[0]]);
    c["references"] = json!([{ "columns": [1], "table": 1, "to": [0] }]);
    let no_g = json!({ "operator": "EXISTS", "operand": [], "type": "BOOLEAN",
                       "query": project(scan(0), vec![lit("1", "INTEGER")]) });
    let lonely = project(filter(scan(2), pred("NOT", vec![no_g])), vec![col(0, "INTEGER")]);
    match bounded(vec![g, p, c], lonely, none(2, 0), 1) {
        Ok(Bounded::Different { model, exact: true, rows: 1 }) => {
            assert!(model.tables.iter().all(|t| t.name != "p"), "{}", model.summary());
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_parent_takes_a_row_for_each_reference_into_it() {
    // `c(id, a REFERENCES p, b REFERENCES p)`, both NOT NULL: one row of `c` with `a <> b` needs
    // two rows of `p`, so the bound of one row a table read gives `p` two.
    let p = table("p", &["INTEGER"], &[false], &[&[0]]);
    let mut c = table("c", &["INTEGER", "INTEGER", "INTEGER"], &[false, false, false], &[&[0]]);
    c["references"] = json!([
        { "columns": [1], "table": 0, "to": [0] },
        { "columns": [2], "table": 0, "to": [0] },
    ]);
    let apart = pred("<>", vec![col(1, "INTEGER"), col(2, "INTEGER")]);
    let a = |cond: Value| project(filter(scan(1), cond), vec![col(1, "INTEGER")]);
    let schemas = vec![p, c];
    match bounded(schemas.clone(), a(apart), a(lit("false", "BOOLEAN")), 1) {
        Ok(Bounded::Different { model, exact: true, rows: 1 }) => {
            let p = model.tables.iter().find(|t| t.name == "p").expect("p holds the parents");
            assert_eq!(p.rows.len(), 2, "{}", model.summary());
            parents_held(&model, &schemas).unwrap();
        }
        other => panic!("{other:?}"),
    }
    // Two tables read, `c1(id, a REFERENCES p)` and `c2(id, b REFERENCES p)`, one row each, and
    // `c1.a <> c2.b`: `p` takes a row for each.
    let p = table("p", &["INTEGER"], &[false], &[&[0]]);
    let child = |name: &str| {
        let mut c = table(name, &["INTEGER", "INTEGER"], &[false, false], &[&[0]]);
        c["references"] = json!([{ "columns": [1], "table": 0, "to": [0] }]);
        c
    };
    let schemas = vec![p, child("c1"), child("c2")];
    let pairs = |cond: Value| {
        let both = join(scan(1), scan(2), "INNER", lit("true", "BOOLEAN"));
        project(filter(both, cond), vec![col(1, "INTEGER")])
    };
    let apart = pred("<>", vec![col(1, "INTEGER"), col(3, "INTEGER")]);
    match bounded(schemas.clone(), pairs(apart), pairs(lit("false", "BOOLEAN")), 1) {
        Ok(Bounded::Different { model, exact: true, rows: 1 }) => {
            let p = model.tables.iter().find(|t| t.name == "p").expect("p holds the parents");
            assert_eq!(p.rows.len(), 2, "{}", model.summary());
            parents_held(&model, &schemas).unwrap();
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_parents_check_reaches_the_rows_that_refer_to_it() {
    // `c.p_id >= 0` by c's CHECK, `p.id < 0` by p's, and every `p_id` references `p.id`: no
    // database has a row of `c`. The queries read `c` alone; `p` is in the problem all the same,
    // with its CHECK, so the two are equivalent, and no bound finds a model.
    let mut p = table("p", &["INTEGER"], &[false], &[&[0]]);
    p["violations"] = json!([pred(">=", vec![col(0, "INTEGER"), lit("0", "INTEGER")])]);
    let mut c = table("c", &["INTEGER", "INTEGER", "INTEGER"], &[false, false, true], &[&[0]]);
    c["violations"] = json!([pred("<", vec![col(1, "INTEGER"), lit("0", "INTEGER")])]);
    c["references"] = json!([{ "columns": [1], "table": 0, "to": [0] }]);
    let schemas = vec![p, c];
    let v = project(scan(1), vec![col(2, "INTEGER")]);
    let distinct = json!({ "distinct": v.clone() });
    assert_eq!(run(Semantics::Bags, schemas.clone(), v.clone(), distinct.clone()), Ok(Outcome::Equivalent));
    assert_eq!(bounded(schemas.clone(), v.clone(), distinct.clone(), 2), Ok(Bounded::NoModel { rows: 2 }));
    // Without p's CHECK, two rows of `c` with one `v` tell them apart.
    let mut open = schemas;
    open[0].as_object_mut().unwrap().remove("violations");
    assert!(matches!(run(Semantics::Bags, open, v, distinct), Ok(Outcome::Different { exact: true, .. })));
}

#[test]
fn a_parent_is_in_the_problem_though_no_query_reads_it() {
    // `SELECT id FROM c` reads `c` alone; the printed problem declares `p` and asserts the reference.
    let p = table("p", &["INTEGER"], &[false], &[&[0]]);
    let mut c = table("c", &["INTEGER", "INTEGER"], &[false, false], &[&[0]]);
    c["references"] = json!([{ "columns": [1], "table": 0, "to": [0] }]);
    let all = project(scan(1), vec![col(0, "INTEGER")]);
    let input = Input::parse(&json!({ "schemas": [p, c], "queries": [all.clone(), all] })).unwrap();
    // unbounded, and at two rows a table: `p` has its key either way, and under the bound at most
    // the rows of `c` it may need
    for bound in [None, Some(2)] {
        let text = solo(|| smt2(&input, &Options { bound, ..opts(Semantics::Bags) })).unwrap();
        assert!(text.contains("(declare-") && text.contains("; p: key (0): no two rows agree on it"), "{text}");
        assert_eq!(text.contains("; p: at most 2 rows"), bound.is_some(), "{text}");
        assert!(text.contains("; c: columns (1) reference p (0): every non-null value is the parent's"), "{text}");
    }
}

/// [`run`] within `ms`.
fn within(ms: u64, sem: Semantics, schemas: Vec<Value>, a: Value, b: Value) -> Result<Outcome, Failure> {
    let input = Input::parse(&json!({ "schemas": schemas, "queries": [a, b] })).expect("well-formed");
    let o = Options { timeout_ms: Some(ms), ..opts(sem) };
    solo(|| check(&input, &o))
}

/// Neither a proof nor a model, as cvc5 at the pinned commit answers some pairs under bags that a
/// constraint decides: the answer is not `Different`, within three seconds.
fn not_refuted(sem: Semantics, schemas: Vec<Value>, a: Value, b: Value) -> bool {
    matches!(within(3_000, sem, schemas, a, b), Ok(Outcome::Equivalent | Outcome::Unknown(_)))
}

/// `t(id, u, v)` with `id` the key and `u` UNIQUE but nullable (`Schema::unique`).
fn unique_u(unique: bool) -> Vec<Value> {
    let mut t = table("t", &["INTEGER", "INTEGER", "INTEGER"], &[false, true, true], &[&[0]]);
    if unique {
        t["unique"] = json!([[1]]);
    }
    vec![t]
}

#[test]
fn a_unique_column_that_may_be_null_holds_one_row_a_value() {
    // Issue #414: `SELECT v FROM t WHERE u = 1` against `SELECT DISTINCT v FROM t WHERE u = 1`.
    // At most one row has `u = 1`, so the two are equivalent: proved under sets, no model under
    // bags, at any size (the unbounded bags problem times out: the constraint filters the table,
    // and cvc5's static learning reads a key only of the table itself).
    let v_where = |c: Value| project(filter(scan(0), c), vec![col(2, "INTEGER")]);
    let one = v_where(pred("=", vec![col(1, "INTEGER"), lit("1", "INTEGER")]));
    let distinct = json!({ "distinct": one.clone() });
    assert_eq!(run(Semantics::Sets, unique_u(true), one.clone(), distinct.clone()), Ok(Outcome::Equivalent));
    assert!(not_refuted(Semantics::Bags, unique_u(true), one.clone(), distinct.clone()));
    assert_eq!(bounded(unique_u(true), one.clone(), distinct.clone(), 3), Ok(Bounded::NoModel { rows: 3 }));
    // Without it, two rows with `u = 1` tell them apart.
    assert!(matches!(run(Semantics::Bags, unique_u(false), one, distinct), Ok(Outcome::Different { exact: true, .. })));
    // NULLs may repeat: two rows with a NULL `u` and one `v` tell `WHERE u IS NULL` apart.
    let nulls = v_where(pred("IS NULL", vec![col(1, "INTEGER")]));
    let distinct = json!({ "distinct": nulls.clone() });
    match bounded(unique_u(true), nulls, distinct, 3) {
        Ok(Bounded::Different { model, exact: true, rows: 2 }) => {
            assert!(model.tables[0].rows.iter().all(|(cells, _)| cells[1].is_none()), "{}", model.summary())
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_key_holds_under_set_semantics_too() {
    // `t(k, v)` keyed by `k`: two rows that agree on `k` and differ on `v` are none, so the
    // self-join that finds them is empty: proved under sets, and never refuted under bags.
    let keyed = |key: &[&[usize]]| vec![table("t", &["INTEGER", "INTEGER"], &[false, true], key)];
    let clash = pred(
        "AND",
        vec![
            pred("=", vec![col(0, "INTEGER"), col(2, "INTEGER")]),
            pred("<>", vec![col(1, "INTEGER"), col(3, "INTEGER")]),
        ],
    );
    let found = project(join(scan(0), scan(0), "INNER", clash), vec![col(1, "INTEGER")]);
    let none = project(filter(scan(0), lit("false", "BOOLEAN")), vec![col(1, "INTEGER")]);
    assert_eq!(run(Semantics::Sets, keyed(&[&[0]]), found.clone(), none.clone()), Ok(Outcome::Equivalent));
    assert!(not_refuted(Semantics::Bags, keyed(&[&[0]]), found.clone(), none.clone()));
    assert_eq!(bounded(keyed(&[&[0]]), found.clone(), none.clone(), 2), Ok(Bounded::NoModel { rows: 2 }));
    // Without the key, two such rows tell them apart.
    let open = run(Semantics::Sets, keyed(&[]), found.clone(), none.clone());
    assert!(matches!(open, Ok(Outcome::Different { exact: true, .. })), "{open:?}");
    assert!(matches!(bounded(keyed(&[]), found, none, 2), Ok(Bounded::Different { exact: true, rows: 2, .. })));
}

#[test]
fn an_aggregate_without_group_by_has_one_row_over_an_empty_table_and_one_by_a_key_none() {
    // `SELECT 1 FROM (SELECT COUNT(*) FROM t)` has one row whatever t holds, so it is the same
    // query over another table s; with `GROUP BY b` the two differ when one table is empty, and
    // cvc5 finds such a database, with no uninterpreted symbol in the way.
    let schemas = vec![
        table("t", &["INTEGER", "VARCHAR"], &[true, true], &[]),
        table("s", &["INTEGER", "VARCHAR"], &[true, true], &[]),
    ];
    let one = |i: usize, keys: Vec<Value>| {
        project(group(scan(i), keys, vec![agg("COUNT", "INTEGER", vec![])]), vec![lit("1", "INTEGER")])
    };
    for sem in [Semantics::Bags, Semantics::Sets] {
        assert_eq!(run(sem, schemas.clone(), one(0, vec![]), one(1, vec![])), Ok(Outcome::Equivalent), "{sem:?}");
        let keyed = run(sem, schemas.clone(), one(0, vec![col(1, "VARCHAR")]), one(1, vec![col(1, "VARCHAR")]));
        assert!(matches!(keyed, Ok(Outcome::Different { exact: true, .. })), "{sem:?}: {keyed:?}");
    }
}

fn bounded(schemas: Vec<Value>, a: Value, b: Value, bound: u32) -> Result<Bounded, Failure> {
    let input = Input::parse(&json!({ "schemas": schemas, "queries": [a, b] })).expect("well-formed");
    solo(|| check_bounded(&input, &Options { bound: Some(bound), ..opts(Semantics::Bags) }))
}

/// The smallest database comes first: `COUNT(*)` and `COUNT(a)` part on one row with a null `a`,
/// which the bounded tables find where the unbounded encoding's fold reasoning may not.
#[test]
fn bounded_tables_find_the_smallest_model() {
    let star = group(scan(0), vec![col(1, "VARCHAR")], vec![agg("COUNT", "INTEGER", vec![])]);
    let of_a = group(scan(0), vec![col(1, "VARCHAR")], vec![agg("COUNT", "INTEGER", vec![col(0, "INTEGER")])]);
    match bounded(t(), star, of_a, 3) {
        Ok(Bounded::Different { model, exact: true, rows: 1 }) => {
            assert_eq!(model.tables[0].rows.len(), 1, "{}", model.summary());
            assert!(model.tables[0].rows[0].0[0].is_none(), "{}", model.summary());
        }
        other => panic!("{other:?}"),
    }
}

/// `SELECT DISTINCT a` and `SELECT a` part only on two rows with one `a`: no model with one row a
/// table, which is no proof, and a model with two.
#[test]
fn a_bounded_table_repeats_a_row_and_no_model_is_no_proof() {
    let a = project(scan(0), vec![col(0, "INTEGER")]);
    let distinct = json!({ "distinct": a.clone() });
    assert_eq!(bounded(t(), a.clone(), distinct.clone(), 1), Ok(Bounded::NoModel { rows: 1 }));
    match bounded(t(), a, distinct, 2) {
        Ok(Bounded::Different { model, exact: true, rows: 2 }) => {
            let rows = &model.tables[0].rows;
            let n: u64 = rows.iter().map(|(_, m)| m).sum();
            assert_eq!(n, 2, "{}", model.summary());
            assert!(rows.len() == 1 || rows[0].0[0] == rows[1].0[0], "one `a` twice: {}", model.summary());
        }
        other => panic!("{other:?}"),
    }
}

/// A key holds row by row: two rows of a keyed table differ on the key, so `DISTINCT` over a key
/// changes nothing up to the bound.
#[test]
fn a_bounded_table_keeps_its_key() {
    let keyed = vec![table("t", &["INTEGER", "VARCHAR"], &[false, true], &[&[0]])];
    let a = project(scan(0), vec![col(0, "INTEGER")]);
    let distinct = json!({ "distinct": a.clone() });
    assert_eq!(bounded(keyed, a, distinct, 3), Ok(Bounded::NoModel { rows: 3 }));
}

/// `SELECT a FROM t WHERE b <op> '<text>'`, the comparison native: code point order, as the
/// frontend emits it under `COLLATE "C"` and in the MySQL dialect.
fn where_b(op: &str, text: &str) -> Value {
    project(filter(scan(0), pred(op, vec![col(1, "VARCHAR"), lit(text, "VARCHAR")])), vec![col(0, "INTEGER")])
}

/// The one string of a model of `t` with one row, as the row is written with it.
fn the_string(model: &Model) -> String {
    let rows = &model.tables[0].rows;
    assert_eq!(rows.len(), 1, "{}", model.summary());
    rows[0].0[1].clone().expect("a string")
}

fn as_mysql(schemas: Vec<Value>, a: Value, b: Value) -> Input {
    Input::parse(&json!({ "schemas": schemas, "queries": [a, b], "dialect": "mysql" })).expect("well-formed")
}

/// #463: `b > 'a'` and `b >= 'b'` part on a string between the two, and the least one cvc5 knows
/// is `a` and U+0000, which PostgreSQL's text does not hold. The model's string is one it holds,
/// and it is written whole: it was written `'a'`, cut at the U+0000, on which the two agree.
#[test]
fn a_model_string_is_one_postgres_holds_and_is_written_whole() {
    let between = |s: &str| s.len() > 3 && s.starts_with("'a") && s.ends_with('\'') && !s.contains('\0');
    match run(Semantics::Bags, t(), where_b(">", "a"), where_b(">=", "b")) {
        Ok(Outcome::Different { model, exact: true }) => assert!(between(&the_string(&model)), "{}", model.summary()),
        other => panic!("{other:?}"),
    }
    match bounded(t(), where_b(">", "a"), where_b(">=", "b"), 3) {
        Ok(Bounded::Different { model, exact: true, rows: 1 }) => {
            assert!(between(&the_string(&model)), "{}", model.summary())
        }
        other => panic!("{other:?}"),
    }
}

/// No string of PostgreSQL's is below U+0001 but the empty one, and none lies between `'a'` and
/// `a` followed by U+0001: without U+0000 each pair is equivalent, and each was refuted on a row
/// with it (#463). The first is proved by the second question. The second is not refuted: cvc5
/// does not always finish its proof, nor its search past one row.
#[test]
fn postgres_text_has_no_string_with_u0000() {
    let below = pred("<", vec![col(1, "VARCHAR"), lit("\u{1}", "VARCHAR")]);
    let not_empty = pred("<>", vec![col(1, "VARCHAR"), lit("", "VARCHAR")]);
    let least = project(filter(scan(0), pred("AND", vec![below, not_empty])), vec![col(0, "INTEGER")]);
    let none = project(filter(scan(0), lit("false", "BOOLEAN")), vec![col(0, "INTEGER")]);
    assert_eq!(run(Semantics::Bags, t(), least.clone(), none.clone()), Ok(Outcome::Equivalent));
    assert_eq!(bounded(t(), least, none, 2), Ok(Bounded::NoModel { rows: 2 }));
    let (after_a, from_a1) = (where_b(">", "a"), where_b(">=", "a\u{1}"));
    match within(3_000, Semantics::Bags, t(), after_a.clone(), from_a1.clone()) {
        Ok(Outcome::Equivalent | Outcome::Unknown(_)) => {}
        other => panic!("{other:?}"),
    }
    assert_eq!(bounded(t(), after_a, from_a1, 1), Ok(Bounded::NoModel { rows: 1 }));
}

/// MySQL's `utf8mb4` holds U+0000, so there the same pair differs, on `a` and U+0000 exactly, and
/// the row is written with both characters.
#[test]
fn mysql_text_holds_u0000_and_the_model_writes_it() {
    let input = as_mysql(t(), where_b(">", "a"), where_b(">=", "a\u{1}"));
    match solo(|| check(&input, &opts(Semantics::Bags))) {
        Ok(Outcome::Different { model, exact: true }) => assert_eq!(the_string(&model), "'a\0'", "{}", model.summary()),
        other => panic!("{other:?}"),
    }
    match solo(|| check_bounded(&input, &Options { bound: Some(2), ..opts(Semantics::Bags) })) {
        Ok(Bounded::Different { model, exact: true, rows: 1 }) => {
            assert_eq!(the_string(&model), "'a\0'", "{}", model.summary())
        }
        other => panic!("{other:?}"),
    }
}

/// A surrogate is no character in either engine: no string of one character lies between U+D7FF
/// and U+E000.
#[test]
fn no_text_holds_a_surrogate() {
    let one = pred("LIKE", vec![col(1, "VARCHAR"), lit("_", "VARCHAR")]);
    let above = pred(">", vec![col(1, "VARCHAR"), lit("\u{d7ff}", "VARCHAR")]);
    let below = pred("<", vec![col(1, "VARCHAR"), lit("\u{e000}", "VARCHAR")]);
    let between = project(filter(scan(0), pred("AND", vec![one, above, below])), vec![col(0, "INTEGER")]);
    let none = project(filter(scan(0), lit("false", "BOOLEAN")), vec![col(0, "INTEGER")]);
    assert_eq!(bounded(t(), between.clone(), none.clone(), 2), Ok(Bounded::NoModel { rows: 2 }));
    let input = as_mysql(t(), between, none);
    assert_eq!(
        solo(|| check_bounded(&input, &Options { bound: Some(2), ..opts(Semantics::Bags) })),
        Ok(Bounded::NoModel { rows: 2 })
    );
}

/// The first question is the one it always was: the tables' strings are held to the engine's
/// alphabet only when it is asked again.
#[test]
fn the_first_question_takes_no_alphabet() {
    let input = Input::parse(&json!({ "schemas": t(), "queries": [where_b(">", "a"), where_b(">=", "b")] })).expect("well-formed");
    let text = solo(|| smt2(&input, &opts(Semantics::Bags))).expect("encoded");
    assert!(!text.contains("every string is one"), "{text}");
    assert!(!text.contains("re.range"), "{text}");
}

/// `t(id, a)`, nothing known of it but what the plan says it lacks (`Schema::left_out`).
fn lacking(left_out: Value) -> Vec<Value> {
    let mut t = table("t", &["INTEGER", "INTEGER"], &[true, true], &[]);
    t["left_out"] = left_out;
    vec![t]
}

#[test]
fn a_model_that_may_break_a_constraint_the_plan_lacks_is_a_candidate() {
    // Issue #462: `SELECT id FROM t WHERE a > 0` against `SELECT id FROM t`, which one row with
    // `a` 0 or NULL tells apart. With `CHECK (a > 0)` on the table and not in the plan, that row
    // is one the engine refuses, and the pair is equivalent.
    let ids = |r: Value| project(r, vec![col(0, "INTEGER")]);
    let positive = ids(filter(scan(0), pred(">", vec![col(1, "INTEGER"), lit("0", "INTEGER")])));
    let all = ids(scan(0));
    let run = |left_out: Value| run(Semantics::Bags, lacking(left_out), positive.clone(), all.clone());
    // A plan that lacks nothing claims its model.
    assert!(matches!(run(json!([])), Ok(Outcome::Different { exact: true, .. })));
    // One that lacks a CHECK does not, of a model with a row of the table, and says which.
    let check = json!([{ "what": "CHECK (a > 0): its condition is not lowered", "rows": 1 }]);
    match run(check.clone()) {
        Ok(Outcome::Different { model, exact: false }) => {
            assert_eq!(model.left_out, ["t: CHECK (a > 0): its condition is not lowered"], "{}", model.summary())
        }
        other => panic!("{other:?}"),
    }
    match bounded(lacking(check), positive.clone(), all.clone(), 3) {
        Ok(Bounded::Different { model, exact: false, rows: 1 }) => assert_eq!(model.left_out.len(), 1),
        other => panic!("{other:?}"),
    }
    // A uniqueness takes two rows to break: the model of one row is a database of the pair.
    let unique = json!([{ "what": "UNIQUE (a), which is deferrable", "rows": 2 }]);
    match bounded(lacking(unique.clone()), positive, all, 3) {
        Ok(Bounded::Different { model, exact: true, rows: 1 }) => assert!(model.left_out.is_empty()),
        other => panic!("{other:?}"),
    }
    // `SELECT a FROM t` against `SELECT DISTINCT a FROM t` takes two rows that agree on `a`,
    // which that uniqueness forbids: a candidate.
    let a = project(scan(0), vec![col(1, "INTEGER")]);
    let distinct = json!({ "distinct": a.clone() });
    match bounded(lacking(unique), a.clone(), distinct.clone(), 3) {
        Ok(Bounded::Different { model, exact: false, rows: 2 }) => {
            assert_eq!(model.left_out, ["t: UNIQUE (a), which is deferrable"], "{}", model.summary())
        }
        other => panic!("{other:?}"),
    }
    // Unbounded, cvc5 may give the one row twice: a multiplicity of two is two rows.
    match self::run(Semantics::Bags, lacking(json!([{ "what": "UNIQUE (a)", "rows": 2 }])), a, distinct) {
        Ok(Outcome::Different { model, exact }) => {
            let held: u64 = model.tables[0].rows.iter().map(|(_, n)| n).sum();
            assert!(held >= 2 && !exact, "{}", model.summary())
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_model_over_a_table_no_number_of_rows_escapes_is_a_candidate_when_the_table_is_empty() {
    // The rows of `unnest($1)` are a table the plan does not hold to the array `$1` is given: its
    // entry says no rows, and a model in which the table is empty is as little a database of the
    // pair as one in which it is not. `SELECT id FROM s` against `SELECT s.id FROM s, t` part on
    // an `s` of one row where `t` is empty, and at one row a table nowhere else.
    let s = table("s", &["INTEGER"], &[true], &[]);
    let mut t = table("t", &["INTEGER"], &[true], &[]);
    let what = "the rows of unnest($1::int4[]), which the plan does not hold to the arrays its parameters are given";
    t["left_out"] = json!([{ "what": what, "rows": 0 }]);
    let schemas = vec![s, t];
    let ids = project(scan(0), vec![col(0, "INTEGER")]);
    let crossed = project(join(scan(0), scan(1), "INNER", lit("true", "BOOLEAN")), vec![col(0, "INTEGER")]);
    let input = Input::parse(&json!({ "schemas": schemas.clone(), "queries": [ids.clone(), crossed.clone()] })).expect("well-formed");
    assert_eq!(input.schemas[1].left_out[0].rows, 0);
    match bounded(schemas.clone(), ids.clone(), crossed.clone(), 3) {
        Ok(Bounded::Different { model, exact: false, rows: 1 }) => {
            assert!(model.tables[1].rows.is_empty(), "{}", model.summary());
            assert_eq!(model.left_out, [format!("t: {what}")], "{}", model.summary())
        }
        other => panic!("{other:?}"),
    }
    // Unbounded, whatever the table holds.
    match run(Semantics::Bags, schemas, ids, crossed) {
        Ok(Outcome::Different { model, exact: false }) => assert_eq!(model.left_out.len(), 1, "{}", model.summary()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_model_of_a_plan_that_lacks_something_of_the_statements_is_a_candidate() {
    // Two lists of rows under one `ON CONFLICT` clause. No table is read, so no table can say it.
    let rows = |n: &str| json!({ "values": { "schema": ["INTEGER"], "content": [[lit(n, "INTEGER")]] } });
    let what = "what ON CONFLICT does with the rows";
    let plan = |left_out: Value| {
        let mut plan = json!({ "schemas": [], "queries": [rows("7"), rows("8")] });
        if !left_out.is_null() {
            plan["left_out"] = left_out;
        }
        Input::parse(&plan).expect("well-formed")
    };
    let exact = |left_out: Value| match solo(|| check(&plan(left_out), &opts(Semantics::Bags))) {
        Ok(Outcome::Different { model, exact }) => (exact, model.left_out.clone()),
        other => panic!("{other:?}"),
    };
    assert_eq!(exact(Value::Null), (true, vec![]));
    assert_eq!(exact(json!([what])), (false, vec![what.to_string()]));
    // One that does not read is one all the same.
    assert!(!exact(json!([{ "what": what }])).0);
    assert!(!exact(json!(what)).0);
    for (left_out, want) in [(Value::Null, true), (json!([what]), false)] {
        match solo(|| check_bounded(&plan(left_out), &Options { bound: Some(1), ..opts(Semantics::Bags) })) {
            Ok(Bounded::Different { exact, .. }) => assert_eq!(exact, want),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_constraint_the_plan_carries_and_nothing_reads_is_one_it_lacks() {
    // The IR reader passes over an entry it cannot read, and the encoder a CHECK it cannot encode:
    // each widens the databases, and each is a constraint a model's rows may break (#462).
    let mut t = table("t", &["INTEGER", "INTEGER"], &[true, true], &[]);
    t["violations"] = json!([{ "no": "expression" }]);
    t["references"] = json!([{ "columns": [1], "table": 7, "to": [0] }]);
    t["unique"] = json!([[9]]);
    let ids = |r: Value| project(r, vec![col(0, "INTEGER")]);
    let positive = ids(filter(scan(0), pred(">", vec![col(1, "INTEGER"), lit("0", "INTEGER")])));
    let input = Input::parse(&json!({ "schemas": [t], "queries": [positive.clone(), ids(scan(0))] })).expect("well-formed");
    let rows: Vec<u64> = input.schemas[0].left_out.iter().map(|l| l.rows).collect();
    assert_eq!(rows, [1, 1, 2]);
    match solo(|| check(&input, &opts(Semantics::Bags))) {
        Ok(Outcome::Different { model, exact: false }) => assert_eq!(model.left_out.len(), 2, "{:?}", model.left_out),
        other => panic!("{other:?}"),
    }
    // A CHECK over arithmetic on an opaque value reads, and is not encoded.
    let opaque = call("q_exact_varbinary", "VARBINARY", vec![lit("POWER", "VARCHAR"), col(1, "INTEGER")]);
    let mut t = table("t", &["INTEGER", "INTEGER"], &[true, true], &[]);
    t["violations"] = json!([pred("IS NULL", vec![call("-", "VARBINARY", vec![opaque])])]);
    match run(Semantics::Bags, vec![t], positive, ids(scan(0))) {
        Ok(Outcome::Different { model, exact: false }) => {
            assert_eq!(model.left_out, ["t: CHECK 0, which the encoding does not read"])
        }
        other => panic!("{other:?}"),
    }
}

/// `t(id INTEGER, x <ty>)`, both nullable, no key, with `x` held to what its declared type holds
/// (`Schema::limits`, #470): `{"numeric": [2, 0]}`, `{"length": 3}`, `{"bits": 16}`.
fn limited(ty: &str, limit: Value) -> Vec<Value> {
    let mut t = table("t", &["INTEGER", ty], &[true, true], &[]);
    let mut entry = limit;
    entry["column"] = json!(1);
    t["limits"] = json!([entry]);
    vec![t]
}

/// `SELECT id FROM t WHERE x <op> <value>`, and `SELECT id FROM t WHERE false`.
fn ids_where(op: &str, ty: &str, value: &str) -> Value {
    project(filter(scan(0), pred(op, vec![col(1, ty), lit(value, ty)])), vec![col(0, "INTEGER")])
}
fn no_ids() -> Value {
    project(filter(scan(0), lit("false", "BOOLEAN")), vec![col(0, "INTEGER")])
}

/// The `x` of a model of `t` with one row.
fn the_x(model: &Model) -> String {
    let rows = &model.tables[0].rows;
    assert_eq!(rows.len(), 1, "{}", model.summary());
    rows[0].0[1].clone().expect("a value")
}

/// #470: `x > 4` and `x >= 5` part on a number between the two, and a `NUMERIC(2,0)` column holds
/// none: PostgreSQL rounds `19/4` to 5 as it stores it. The pair was refuted on that row, the
/// model called exact. Held to the column's scale, it is proved, and no database up to the bound
/// tells the two apart.
#[test]
fn a_numeric_column_holds_only_the_numbers_of_its_scale() {
    let (above, from) = (ids_where(">", "REAL", "4"), ids_where(">=", "REAL", "5"));
    let scale_0 = || limited("REAL", json!({ "numeric": [2, 0] }));
    assert_eq!(run(Semantics::Bags, scale_0(), above.clone(), from.clone()), Ok(Outcome::Equivalent));
    assert_eq!(run(Semantics::Sets, scale_0(), above.clone(), from.clone()), Ok(Outcome::Equivalent));
    assert_eq!(bounded(scale_0(), above.clone(), from.clone(), 3), Ok(Bounded::NoModel { rows: 3 }));
    // A column held to nothing takes the number between: a bare `numeric` holds it.
    let bare = vec![table("t", &["INTEGER", "REAL"], &[true, true], &[])];
    match run(Semantics::Bags, bare, above.clone(), from) {
        Ok(Outcome::Different { model, exact: true }) => assert!(the_x(&model).contains('/'), "{}", model.summary()),
        other => panic!("{other:?}"),
    }
    // A pair that differs, differs on a number the column holds: 5, and no other.
    let from_6 = ids_where(">=", "REAL", "6");
    match run(Semantics::Bags, scale_0(), above.clone(), from_6.clone()) {
        Ok(Outcome::Different { model, exact: true }) => assert_eq!(the_x(&model), "5", "{}", model.summary()),
        other => panic!("{other:?}"),
    }
    match bounded(scale_0(), above, from_6, 3) {
        Ok(Bounded::Different { model, exact: true, rows: 1 }) => assert_eq!(the_x(&model), "5", "{}", model.summary()),
        other => panic!("{other:?}"),
    }
    // Two digits after the point: nothing between 1 and 1.01.
    let scale_2 = || limited("REAL", json!({ "numeric": [8, 2] }));
    let (above_1, from_101) = (ids_where(">", "REAL", "1"), ids_where(">=", "REAL", "1.01"));
    assert_eq!(run(Semantics::Bags, scale_2(), above_1.clone(), from_101), Ok(Outcome::Equivalent));
    match run(Semantics::Bags, scale_2(), above_1, ids_where(">=", "REAL", "1.02")) {
        Ok(Outcome::Different { model, exact: true }) => assert_eq!(the_x(&model), "101/100", "{}", model.summary()),
        other => panic!("{other:?}"),
    }
}

/// A `NUMERIC(3,1)` holds no number of three digits before the point: PostgreSQL refuses 100
/// (`numeric field overflow`), and no model has one. That is no proof of `x >= 100` against no
/// row at all, though: the column holds `NaN`, which PostgreSQL orders above every number, and
/// `x >= 100` returns a row of it. So the answer is neither, and says what it is: the queries
/// agree on every database of numbers. Nothing is below every number, and `x <= -100` is proved.
/// MySQL's `DECIMAL(3,1)` has no `NaN`, and there both are proved.
///
/// And the scale may be negative, or above the precision, as PostgreSQL 15 has them: a
/// `NUMERIC(3,-2)` holds the hundreds below 100000, and a `NUMERIC(2,4)` the ten-thousandths
/// below a hundredth.
#[test]
fn a_numeric_column_holds_only_the_numbers_of_its_precision() {
    let none = no_ids();
    let run = |limit: Value, a: Value| run(Semantics::Bags, limited("REAL", limit), a, none.clone());
    let mysql = |limit: Value, a: Value| {
        let input = as_mysql(limited("REAL", limit), a, none.clone());
        solo(|| check(&input, &opts(Semantics::Bags)))
    };
    let only_a_nan = |got: Result<Outcome, Failure>, column: &str| match got {
        Ok(Outcome::Unknown(why)) => {
            assert!(why.contains("every database of numbers") && why.contains(column) && why.contains("NaN"), "{why}")
        }
        other => panic!("{other:?}"),
    };
    let tenths = json!({ "numeric": [3, 1] });
    only_a_nan(run(tenths.clone(), ids_where(">=", "REAL", "100")), "in column 1 of t, a NUMERIC(3,1)");
    assert_eq!(mysql(tenths.clone(), ids_where(">=", "REAL", "100")), Ok(Outcome::Equivalent));
    assert_eq!(run(tenths.clone(), ids_where("<=", "REAL", "-100")), Ok(Outcome::Equivalent));
    assert_eq!(mysql(tenths.clone(), ids_where("<=", "REAL", "-100")), Ok(Outcome::Equivalent));
    // A pair that differs, differs on a number the column holds, in either dialect.
    for got in [run(tenths.clone(), ids_where(">", "REAL", "99.8")), mysql(tenths.clone(), ids_where(">", "REAL", "99.8"))] {
        match got {
            Ok(Outcome::Different { model, exact: true }) => assert_eq!(the_x(&model), "999/10", "{}", model.summary()),
            other => panic!("{other:?}"),
        }
    }
    // Under bounded model finding likewise: no model is claimed, and no size is called checked
    // that a `NaN` may tell the queries apart at.
    match bounded(limited("REAL", tenths.clone()), ids_where(">=", "REAL", "100"), none.clone(), 2) {
        Ok(Bounded::Unknown { why, checked: Some(0) }) => assert!(why.contains("NaN"), "{why}"),
        other => panic!("{other:?}"),
    }
    let input = as_mysql(limited("REAL", tenths), ids_where(">=", "REAL", "100"), none.clone());
    let at_3 = Options { bound: Some(3), ..opts(Semantics::Bags) };
    assert_eq!(solo(|| check_bounded(&input, &at_3)), Ok(Bounded::NoModel { rows: 3 }));
    // Each size is told as it is ruled out, for a caller that stops waiting for a search cvc5
    // does not come back from.
    let told = std::cell::RefCell::new(Vec::new());
    assert_eq!(solo(|| check_bounded_with(&input, &at_3, &|k| told.borrow_mut().push(k))), Ok(Bounded::NoModel { rows: 3 }));
    assert_eq!(told.into_inner(), [0, 1, 2, 3]);

    let hundreds = json!({ "numeric": [3, -2] });
    let between = pred("AND", vec![
        pred(">", vec![col(1, "REAL"), lit("0", "REAL")]),
        pred("<", vec![col(1, "REAL"), lit("100", "REAL")]),
    ]);
    let between = project(filter(scan(0), between), vec![col(0, "INTEGER")]);
    assert_eq!(run(hundreds.clone(), between), Ok(Outcome::Equivalent));
    only_a_nan(run(hundreds.clone(), ids_where(">=", "REAL", "100000")), "a NUMERIC(3,-2)");
    assert_eq!(mysql(hundreds.clone(), ids_where(">=", "REAL", "100000")), Ok(Outcome::Equivalent));
    match run(hundreds, ids_where(">", "REAL", "99800")) {
        Ok(Outcome::Different { model, exact: true }) => assert_eq!(the_x(&model), "99900", "{}", model.summary()),
        other => panic!("{other:?}"),
    }
    let small = json!({ "numeric": [2, 4] });
    only_a_nan(run(small.clone(), ids_where(">=", "REAL", "0.01")), "a NUMERIC(2,4)");
    assert_eq!(mysql(small.clone(), ids_where(">=", "REAL", "0.01")), Ok(Outcome::Equivalent));
    match run(small, ids_where(">", "REAL", "0.0098")) {
        Ok(Outcome::Different { model, exact: true }) => assert_eq!(the_x(&model), "99/10000", "{}", model.summary()),
        other => panic!("{other:?}"),
    }
}

/// A `VARCHAR(3)` holds no string of four characters: PostgreSQL refuses `'AAAA'` (`value too
/// long`), on which `x LIKE '____'` was refuted against no row at all.
#[test]
fn a_varchar_column_holds_only_strings_of_its_length() {
    let four = ids_where("LIKE", "VARCHAR", "____");
    let three = || limited("VARCHAR", json!({ "length": 3 }));
    assert_eq!(run(Semantics::Bags, three(), four.clone(), no_ids()), Ok(Outcome::Equivalent));
    assert_eq!(bounded(three(), four.clone(), no_ids(), 2), Ok(Bounded::NoModel { rows: 2 }));
    let length = |model: &Model| the_x(model).chars().count() - 2;
    match run(Semantics::Bags, limited("VARCHAR", json!({ "length": 4 })), four.clone(), no_ids()) {
        Ok(Outcome::Different { model, exact: true }) => assert_eq!(length(&model), 4, "{}", model.summary()),
        other => panic!("{other:?}"),
    }
    // `x LIKE '___%'` is of three characters or more, and here of three.
    let from_three = ids_where("LIKE", "VARCHAR", "___%");
    match bounded(three(), from_three, no_ids(), 2) {
        Ok(Bounded::Different { model, exact: true, rows: 1 }) => assert_eq!(length(&model), 3, "{}", model.summary()),
        other => panic!("{other:?}"),
    }
}

/// A `SMALLINT` holds no 32768, which PostgreSQL refuses (`smallint out of range`), and MySQL's
/// `TINYINT` no 128. A `BIGINT` holds both.
#[test]
fn an_integer_column_holds_only_the_integers_of_its_width() {
    let none = no_ids();
    let run = |bits: u32, a: Value| run(Semantics::Bags, limited("INTEGER", json!({ "bits": bits })), a, none.clone());
    for (bits, most) in [(8, "127"), (16, "32767"), (24, "8388607"), (32, "2147483647"), (64, "9223372036854775807")] {
        let least = format!("-{}", most.parse::<i128>().unwrap() + 1);
        assert_eq!(run(bits, ids_where(">", "INTEGER", most)), Ok(Outcome::Equivalent), "{bits}");
        assert_eq!(run(bits, ids_where("<", "INTEGER", &least)), Ok(Outcome::Equivalent), "{bits}");
        match run(bits, ids_where(">=", "INTEGER", most)) {
            Ok(Outcome::Different { model, exact: true }) => assert_eq!(the_x(&model), most, "{}", model.summary()),
            other => panic!("{bits}: {other:?}"),
        }
        match run(bits, ids_where("<=", "INTEGER", &least)) {
            Ok(Outcome::Different { model, exact: true }) => assert_eq!(the_x(&model), least, "{}", model.summary()),
            other => panic!("{bits}: {other:?}"),
        }
    }
    match run(64, ids_where(">", "INTEGER", "32767")) {
        Ok(Outcome::Different { exact: true, .. }) => {}
        other => panic!("{other:?}"),
    }
    let limit = |bits: u32| limited("INTEGER", json!({ "bits": bits }));
    assert_eq!(bounded(limit(16), ids_where(">", "INTEGER", "32767"), no_ids(), 3), Ok(Bounded::NoModel { rows: 3 }));
}

/// The first question is the one it always was: a table's values are held to their columns'
/// limits only when it is asked again, after a model with a value outside one.
#[test]
fn the_first_question_takes_no_limit() {
    let schemas = limited("REAL", json!({ "numeric": [2, 0] }));
    let queries = [ids_where(">", "REAL", "4"), ids_where(">=", "REAL", "5")];
    let input = Input::parse(&json!({ "schemas": schemas, "queries": queries })).expect("well-formed");
    let text = solo(|| smt2(&input, &opts(Semantics::Bags))).expect("encoded");
    assert!(!text.contains("every value is one"), "{text}");
    assert!(!text.contains("is_int"), "{text}");
}

/// A model may break the engine's alphabet and its column's length at once, and is asked about
/// once for each: between `'a'` and `'b'` cvc5 takes `a` and U+0000, then `a` and U+0001, and a
/// `VARCHAR(1)` holds neither, nor any other string between the two.
#[test]
fn a_model_is_held_to_the_alphabet_and_to_the_limits_together() {
    let one = limited("VARCHAR", json!({ "length": 1 }));
    let (after_a, from_b) = (ids_where(">", "VARCHAR", "a"), ids_where(">=", "VARCHAR", "b"));
    assert_eq!(run(Semantics::Bags, one.clone(), after_a.clone(), from_b.clone()), Ok(Outcome::Equivalent));
    assert_eq!(bounded(one, after_a, from_b, 1), Ok(Bounded::NoModel { rows: 1 }));
}

/// A limit the reader cannot place is a constraint the plan lacks (`Schema::left_out`): one of
/// another type's, one of a column the table does not have, one in a spelling it does not know,
/// and two said of one column. None of them is asserted, and a model of the table is a candidate.
#[test]
fn a_limit_that_does_not_read_is_left_out() {
    let parsed = |limits: Value| {
        let mut t = table("t", &["INTEGER", "REAL"], &[true, true], &[]);
        t["limits"] = limits;
        let queries = [ids_where(">", "REAL", "4"), ids_where(">=", "REAL", "5")];
        Input::parse(&json!({ "schemas": [t], "queries": queries })).expect("well-formed")
    };
    for limits in [
        json!([{ "column": 1, "bits": 16 }]),
        json!([{ "column": 1, "length": 3 }]),
        json!([{ "column": 0, "numeric": [2, 0] }]),
        json!([{ "column": 2, "numeric": [2, 0] }]),
        json!([{ "column": 1, "numeric": [0, 0] }]),
        json!([{ "column": 1, "numeric": [2] }]),
        json!([{ "column": 0, "bits": 12 }]),
        json!([{ "column": 1, "digits": 2 }]),
        json!([{ "numeric": [2, 0] }]),
    ] {
        let input = parsed(limits.clone());
        assert_eq!(input.schemas[0].limits, [None, None], "{limits}");
        assert_eq!(input.schemas[0].left_out.len(), 1, "{limits}");
    }
    let twice = parsed(json!([{ "column": 1, "numeric": [2, 0] }, { "column": 1, "numeric": [3, 0] }]));
    assert_eq!(twice.schemas[0].limits, [None, None]);
    assert_eq!(twice.schemas[0].left_out.len(), 1);
    match solo(|| check(&twice, &opts(Semantics::Bags))) {
        Ok(Outcome::Different { model, exact: false }) => assert_eq!(model.left_out.len(), 1, "{:?}", model.left_out),
        other => panic!("{other:?}"),
    }
    // One that reads is the column's, and nothing is left out.
    let read = parsed(json!([{ "column": 0, "bits": 32 }, { "column": 1, "numeric": [2, 0] }]));
    assert_eq!(read.schemas[0].left_out, []);
    assert_eq!(
        read.schemas[0].limits,
        [Some(sqleq::ir::Limit::Bits(32)), Some(sqleq::ir::Limit::Numeric { precision: 2, scale: 0 })]
    );
}
