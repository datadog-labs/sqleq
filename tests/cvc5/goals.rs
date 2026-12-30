// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! `sqleq-cvc5` answers a plan that lists its pair's goals goal by goal: the pair is proved where
//! every goal is, a model of one goal is the pair's, and a list it does not read in full leaves
//! the pair unanswered.

use std::path::PathBuf;
use std::process::Command;

use serde_json::{json, Value};

const DDL: &str = "CREATE TABLE t (id INT PRIMARY KEY, a INT, b INT NOT NULL);";

/// The frontend's plan of a pair, as the job the binary reads.
fn job(name: &str, pair: &str) -> Value {
    let plan = sqleq::lower_sql(&format!("{DDL}\n{pair}")).unwrap_or_else(|e| panic!("{pair} does not lower: {e}"));
    json!({ "name": name, "ir": plan })
}

fn run(name: &str, jobs: &[Value], flags: &[&str]) -> Vec<Value> {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("cvc5-goals-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (input, output) = (dir.join("jobs.jsonl"), dir.join("results.jsonl"));
    let lines: Vec<String> = jobs.iter().map(Value::to_string).collect();
    std::fs::write(&input, lines.join("\n") + "\n").unwrap();
    let _ = std::fs::remove_file(&output);
    let out = Command::new(env!("CARGO_BIN_EXE_sqleq-cvc5"))
        .arg(&input)
        .arg(&output)
        .arg("--timeout-ms=60000")
        .args(flags)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let rows = std::fs::read_to_string(&output).unwrap_or_default().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    std::fs::remove_dir_all(&dir).unwrap();
    rows
}

fn said(row: &Value) -> (&str, Option<&str>) {
    (row["verdict"].as_str().unwrap(), row["goal"].as_str())
}

/// Two `UPDATE … RETURNING` that leave the same table and return the same rows, under two
/// spellings of one predicate.
const SAME: &str = "UPDATE t SET a = 1 WHERE b = 2 OR b = 3 RETURNING a;
                    UPDATE t SET a = 1 WHERE b = 3 OR b = 2 RETURNING a;";

/// Two that leave the same table, the second skipping only rows that hold the value already, and
/// so do not return the same rows: the first goal holds and the second does not.
const GUARDED: &str = "UPDATE t SET a = 1 WHERE b = 2 RETURNING a;
                       UPDATE t SET a = 1 WHERE b = 2 AND a IS DISTINCT FROM 1 RETURNING a;";

#[test]
fn a_pair_is_proved_where_every_goal_is() {
    let rows = run("same", &[job("same", SAME)], &[]);
    assert_eq!(said(&rows[0]), ("EQ", None), "{rows:?}");
}

/// The rows the two statements return differ on a row that already holds the value: a model of the
/// second goal, which is a model of the plan.
#[test]
fn a_model_of_one_goal_is_the_pairs() {
    let rows = run("guarded", &[job("guarded", GUARDED)], &[]);
    assert_eq!(said(&rows[0]), ("NEQ", Some("returning")), "{rows:?}");
    assert_eq!(rows[0]["model_exact"], json!(true), "{rows:?}");
    assert!(rows[0]["counterexample"].as_str().is_some_and(|c| c.contains('t')), "{rows:?}");
}

/// The goals are what is answered, not the plan's own two queries: with the first goal's two
/// queries made the plan's, which are then one tree, the pair still has its model.
#[test]
fn the_goals_are_answered_and_not_the_plans_own_queries() {
    let mut job = job("guarded", GUARDED);
    let rows_goal = job["ir"]["goals"][0]["plan"]["queries"].clone();
    job["ir"]["queries"] = json!([rows_goal[0], rows_goal[0]]);
    let rows = run("own-queries", &[job], &[]);
    assert_eq!(said(&rows[0]), ("NEQ", Some("returning")), "{rows:?}");
}

#[test]
fn goals_that_are_each_one_tree_are_a_literal_answer() {
    let mut job = job("guarded", GUARDED);
    for k in 0..2 {
        let first = job["ir"]["goals"][k]["plan"]["queries"][0].clone();
        job["ir"]["goals"][k]["plan"]["queries"][1] = first;
    }
    let rows = run("literal", &[job], &[]);
    assert_eq!(said(&rows[0]), ("EQ", None), "{rows:?}");
    assert_eq!(rows[0]["literal"], json!(true));
}

#[test]
fn a_list_that_is_not_read_in_full_leaves_the_pair_unanswered() {
    let whole = job("same", SAME);
    let with = |name: &str, goals: Value| {
        let mut job = whole.clone();
        job["name"] = json!(name);
        job["ir"]["goals"] = goals;
        job
    };
    let first = whole["ir"]["goals"][0].clone();
    let mut assumed = whole["ir"]["goals"][1].clone();
    assumed["role"] = json!("assumption");
    let jobs = [
        with("empty", json!([])),
        with("assumption", json!([first, assumed])),
        with("no-plan", json!([{"name": "rows", "role": "claim"}])),
        // And the run goes on: the next job is answered.
        whole.clone(),
    ];
    let rows = run("refused", &jobs, &[]);
    let read: Vec<(&str, &str, bool)> = rows
        .iter()
        .map(|r| (r["name"].as_str().unwrap(), r["verdict"].as_str().unwrap(), r["refused"].as_str().is_some_and(|w| w.starts_with("goals:"))))
        .collect();
    assert_eq!(
        read,
        [("empty", "NOTRANS", true), ("assumption", "NOTRANS", true), ("no-plan", "NOTRANS", true), ("same", "EQ", false)],
        "{rows:?}"
    );
}

/// Under `--bound`, no model within the bound is said of the pair where it holds of every goal,
/// and a model of one goal within it is the pair's.
#[test]
fn a_bounded_search_asks_every_goal() {
    let rows = run("bounded", &[job("same", SAME), job("guarded", GUARDED)], &["--bound=2"]);
    assert_eq!(said(&rows[0]), ("BOUNDED", None), "{rows:?}");
    assert_eq!(rows[0]["bound"], json!(2), "{rows:?}");
    assert_eq!(said(&rows[1]), ("NEQ", Some("returning")), "{rows:?}");
    assert_eq!(rows[1]["bound"], json!(1), "{rows:?}");
}

#[test]
fn a_dry_run_encodes_every_goal() {
    let rows = run("dry", &[job("same", SAME), job("guarded", GUARDED)], &["--dry-run"]);
    assert_eq!(rows.iter().map(said).collect::<Vec<_>>(), [("TRANSLATED", None), ("TRANSLATED", None)], "{rows:?}");
}
