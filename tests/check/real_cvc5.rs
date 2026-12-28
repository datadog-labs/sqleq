// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The cvc5 axis end to end against the real `sqleq-cvc5`: the driver reads a job, writes its row,
//! and the harness buckets it -- a proof, an exact model, a refusal.
//!
//! sqleq-cvc5 needs a cvc5 library to build, so this skips when no build of it is found -- unless
//! `$SQLEQ_CVC5_BIN` names one, when a missing binary is a failure.

use serde_json::json;
use sqleq::check::axes::cvc5::{self, run_cvc5};
use sqleq::check::case::{ss_slug, Case};
use sqleq::check::discover::Cvc5Driver;
use sqleq::check::util::{is_exe, TempDir};

/// This checkout's root: the tests always run in one.
fn repo() -> &'static std::path::Path {
    sqleq::check::discover::repo().expect("the tests run in a checkout of the repository")
}

fn sqleq_cvc5() -> Option<Cvc5Driver> {
    let bin = match std::env::var("SQLEQ_CVC5_BIN").ok().filter(|b| !b.is_empty()) {
        Some(b) => {
            let p = repo().join(&b);
            assert!(is_exe(&p), "$SQLEQ_CVC5_BIN={b} is not an executable");
            p
        }
        None => ["release", "debug"].iter().map(|p| repo().join("target").join(p).join("sqleq-cvc5")).find(|b| is_exe(b))?,
    };
    let bin = bin.canonicalize().unwrap().to_string_lossy().into_owned();
    Some(Cvc5Driver { bin, semantics: "bags".into(), options: Vec::new(), mem_bytes: None, bound: None })
}

#[test]
fn rows_are_bucketed() {
    let Some(driver) = sqleq_cvc5() else {
        eprintln!("skipped: sqleq-cvc5 is not built (set $SQLEQ_CVC5_BIN to require it)");
        return;
    };
    let dir = TempDir::new("sqleq-cvc5-test-").unwrap();
    let d = dir.path();
    let schema = json!([{"name": "t", "types": ["INTEGER"], "key": [], "nullable": [true]}]);
    let scan = json!({"scan": 0});
    let one = json!({"operator": "1", "operand": [], "type": "INTEGER"});
    let col = json!({"column": 0, "type": "INTEGER"});
    let filtered = json!({"filter": {"source": scan, "condition": {"operator": "=", "type": "BOOLEAN", "operand": [col, one]}}});
    let sorted = json!({"sort": {"source": scan, "collation": [[0, "INTEGER", "ASCENDING NULLS LAST"]]}});
    let limited = json!({"sort": {"source": scan, "collation": [], "limit": one}});
    let mut cases = Vec::new();
    for (name, ir) in [
        ("same", json!({"schemas": schema, "queries": [scan, scan]})),
        ("proved", json!({"schemas": schema, "queries": [scan, sorted]})),
        ("differs", json!({"schemas": schema, "queries": [scan, filtered]})),
        ("refused", json!({"schemas": schema, "queries": [scan, limited]})),
    ] {
        let plan = d.join(format!("{name}.json"));
        std::fs::write(&plan, ir.to_string()).unwrap();
        cvc5::write_job(name, &plan, &d.join(format!("{}.job.jsonl", ss_slug(name)))).unwrap();
        cases.push(Case::new(name, name));
    }
    cases.push(Case::new("no-job", "no-job"));
    let stats = run_cvc5(&mut cases, d, &driver, 2, Some(20_000), 30.0, &|_| {});
    let got: Vec<(&str, &str)> = cases.iter().map(|c| (c.name.as_str(), c.c_bucket.as_deref().unwrap_or("-"))).collect();
    assert_eq!(
        got,
        [
            ("same", cvc5::PROVED_LITERAL),
            ("proved", cvc5::PROVED),
            ("differs", cvc5::MODEL),
            ("refused", cvc5::UNSUPPORTED),
            ("no-job", cvc5::UNSUPPORTED),
        ]
    );
    assert_eq!(stats.rows, 4);
    assert!(cases[2].c_note.starts_with("t=["), "{}", cases[2].c_note);
    assert_eq!(cases[3].c_note, "unsupported-sort");
}

/// The bounded driver over the same jobs, into the cvc5-bounded axis's fields: a model where the
/// plans differ, `no-model` where no small database tells them apart (the sorted scan, which is the
/// same bag), and the cvc5 axis's fields left alone.
#[test]
fn bounded_rows_are_bucketed_into_their_own_fields() {
    let Some(mut driver) = sqleq_cvc5() else {
        eprintln!("skipped: sqleq-cvc5 is not built (set $SQLEQ_CVC5_BIN to require it)");
        return;
    };
    driver.bound = Some(2);
    let dir = TempDir::new("sqleq-cvc5-bounded-test-").unwrap();
    let d = dir.path();
    let schema = json!([{"name": "t", "types": ["INTEGER"], "key": [], "nullable": [true]}]);
    let scan = json!({"scan": 0});
    let one = json!({"operator": "1", "operand": [], "type": "INTEGER"});
    let col = json!({"column": 0, "type": "INTEGER"});
    let filtered = json!({"filter": {"source": scan, "condition": {"operator": "=", "type": "BOOLEAN", "operand": [col, one]}}});
    let sorted = json!({"sort": {"source": scan, "collation": [[0, "INTEGER", "ASCENDING NULLS LAST"]]}});
    let mut cases = Vec::new();
    for (name, ir) in [
        ("same", json!({"schemas": schema, "queries": [scan, scan]})),
        ("sorted", json!({"schemas": schema, "queries": [scan, sorted]})),
        ("differs", json!({"schemas": schema, "queries": [scan, filtered]})),
    ] {
        let plan = d.join(format!("{name}.json"));
        std::fs::write(&plan, ir.to_string()).unwrap();
        cvc5::write_job(name, &plan, &d.join(format!("{}.job.jsonl", ss_slug(name)))).unwrap();
        cases.push(Case::new(name, name));
    }
    run_cvc5(&mut cases, d, &driver, 2, Some(20_000), 30.0, &|_| {});
    let got: Vec<(&str, &str)> = cases.iter().map(|c| (c.name.as_str(), c.b_bucket.as_deref().unwrap_or("-"))).collect();
    assert_eq!(got, [("same", cvc5::PROVED_LITERAL), ("sorted", cvc5::NO_MODEL), ("differs", cvc5::MODEL)]);
    assert_eq!(cases[1].b_note, "none with at most 2 rows a table");
    assert!(cases.iter().all(|c| c.c_bucket.is_none()));
}

/// A row cvc5 does not come back on is ended by the driver, a grace after its limit (#514). On
/// this join of two small tables cvc5 runs on for minutes past any limit it is given. The case
/// has thirty seconds and the row one: the row is written near its own limit, as a `timeout`,
/// whatever cvc5 does. What is checked is the time, so a cvc5 that learns to answer the pair
/// passes too.
#[test]
fn a_row_ends_at_its_limit_whether_or_not_cvc5_stops() {
    let Some(driver) = sqleq_cvc5() else {
        eprintln!("skipped: sqleq-cvc5 is not built (set $SQLEQ_CVC5_BIN to require it)");
        return;
    };
    let dir = TempDir::new("sqleq-cvc5-limit-test-").unwrap();
    let d = dir.path();
    let int = |c: usize| json!({"column": c, "type": "INTEGER"});
    let one = json!({"operator": "1", "operand": [], "type": "INTEGER"});
    let eq = |a: serde_json::Value, b: serde_json::Value| json!({"operator": "=", "type": "BOOLEAN", "operand": [a, b]});
    let schemas = json!([
        {"name": "team", "types": ["INTEGER", "VARCHAR"], "key": [[0]], "nullable": [false, true]},
        {"name": "staff", "types": ["INTEGER", "INTEGER", "VARCHAR"], "key": [[0]], "nullable": [false, true, true]},
    ]);
    // SELECT name FROM staff WHERE team = 1
    let staff = json!({"filter": {"source": {"scan": 1}, "condition": eq(int(1), one.clone())}});
    let left = json!({"project": {"source": staff, "target": [{"column": 2, "type": "VARCHAR"}]}});
    // SELECT title FROM team JOIN staff ON team.id = staff.team WHERE team.id = 1
    let join = json!({"join": {"kind": "INNER", "left": {"scan": 0}, "right": {"scan": 1}, "condition": eq(int(0), int(3))}});
    let joined = json!({"filter": {"source": join, "condition": eq(int(0), one)}});
    let right = json!({"project": {"source": joined, "target": [{"column": 1, "type": "VARCHAR"}]}});
    let plan = d.join("join.json");
    std::fs::write(&plan, json!({"schemas": schemas, "queries": [left, right]}).to_string()).unwrap();
    cvc5::write_job("join", &plan, &d.join(format!("{}.job.jsonl", ss_slug("join")))).unwrap();
    let mut cases = vec![Case::new("join", "join")];
    run_cvc5(&mut cases, d, &driver, 1, Some(1_000), 30.0, &|_| {});
    let c = &cases[0];
    let ms = c.c_ms.as_ref().and_then(|m| m.as_u64()).expect("the driver wrote the row, with its time");
    assert!(ms < 2_500, "the row had 1 s and a grace of 250 ms, and took {ms} ms: {:?} ({:?})", c.c_bucket, c.c_verdict);
    if c.c_verdict.as_deref() == Some("HANG") {
        assert_eq!(c.c_bucket.as_deref(), Some(cvc5::TIMEOUT));
        assert_eq!(c.c_note, "");
    }
}
