// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The binary answers a plan that lists its pair's goals goal by goal: the pair is proved where
//! every goal is, and a list it does not read in full leaves the pair unanswered.

use std::path::PathBuf;
use std::process::Command;

use serde_json::{json, Value};

const DDL: &str = "CREATE TABLE t (id INT PRIMARY KEY, a INT, b INT NOT NULL);";

/// The frontend's plan of a pair, as the job the binary reads.
fn job(name: &str, pair: &str) -> Value {
    let plan = sqleq::lower_sql(&format!("{DDL}\n{pair}")).unwrap_or_else(|e| panic!("{pair} does not lower: {e}"));
    json!({ "name": name, "schema": "", "ir": plan })
}

fn run(name: &str, jobs: &[Value], flags: &[&str]) -> Vec<Value> {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("goals-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (input, output) = (dir.join("jobs.jsonl"), dir.join("results.jsonl"));
    let lines: Vec<String> = jobs.iter().map(Value::to_string).collect();
    std::fs::write(&input, lines.join("\n") + "\n").unwrap();
    let _ = std::fs::remove_file(&output);
    let out = Command::new(env!("CARGO_BIN_EXE_sqleq-solver")).arg(&input).arg(&output).args(flags).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let rows = std::fs::read_to_string(&output).unwrap_or_default().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    std::fs::remove_dir_all(&dir).unwrap();
    rows
}

fn said(row: &Value) -> (&str, Option<&str>) {
    (row["verdict"].as_str().unwrap(), row["goal"].as_str())
}

/// Two `UPDATE … RETURNING` that leave the same table and return the same rows: both goals are
/// proved, and so is the pair. The predicates are two spellings, so neither goal is two identical
/// trees and each is the prover's.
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

#[test]
fn the_first_goal_that_is_not_proved_is_the_pairs_answer() {
    let rows = run("guarded", &[job("guarded", GUARDED)], &[]);
    assert_eq!(said(&rows[0]), ("NEQ", Some("returning")), "{rows:?}");
}

/// The goals are what is answered, not the plan's own two queries: with the first goal's two
/// queries made the plan's, which are then one tree, the pair is still not proved.
#[test]
fn the_goals_are_answered_and_not_the_plans_own_queries() {
    let mut job = job("guarded", GUARDED);
    let rows_goal = job["ir"]["goals"][0]["plan"]["queries"].clone();
    job["ir"]["queries"] = json!([rows_goal[0], rows_goal[0]]);
    let rows = run("own-queries", &[job], &[]);
    assert_eq!(said(&rows[0]), ("NEQ", Some("returning")), "{rows:?}");
}

/// Every goal two identical trees is tier 0, as one plan's two identical queries are.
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
    let whole = job("guarded", SAME);
    let with = |name: &str, goals: Value| {
        let mut job = whole.clone();
        job["name"] = json!(name);
        job["ir"]["goals"] = goals;
        job
    };
    let first = whole["ir"]["goals"][0].clone();
    // A role this build does not know: what the goal is to the pair is not for it to guess.
    let mut hinted = whole["ir"]["goals"][1].clone();
    hinted["role"] = json!("hint");
    let jobs = [
        with("empty", json!([])),
        with("role", json!([first, hinted])),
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
        [("empty", "NOTRANS", true), ("role", "NOTRANS", true), ("no-plan", "NOTRANS", true), ("guarded", "EQ", false)],
        "{rows:?}"
    );
}

/// A goal that states an assumption is proved or not as a claim is, and the pair is proved only
/// with it.
#[test]
fn an_assumption_is_a_goal_the_pair_is_proved_with() {
    let assume = |name: &str, pair: &str, k: usize| {
        let mut job = job(name, pair);
        job["ir"]["goals"][k]["role"] = json!("assumption");
        job
    };
    let rows = run("assumed", &[assume("proved", SAME, 1), assume("unproved", GUARDED, 1)], &[]);
    assert_eq!(said(&rows[0]), ("EQ", None), "{rows:?}");
    assert_eq!(said(&rows[1]), ("NEQ", Some("returning")), "{rows:?}");
}

/// The plan of an `UPDATE … FROM` whose `SET` reads its `FROM` list, with the assumption that no
/// row matches twice: proved where the joined table has a key, and not without one, where the two
/// statements are one written two ways all the same.
#[test]
fn a_join_update_is_proved_only_where_its_assumption_is() {
    let pair = "UPDATE t SET a = u.x FROM u WHERE u.k = t.b;
                UPDATE t SET a = u.x FROM u WHERE t.b = u.k;";
    let keyed = job("keyed", &format!("CREATE TABLE u (k INT PRIMARY KEY, x INT);\n{pair}"));
    let keyless = job("keyless", &format!("CREATE TABLE u (k INT, x INT);\n{pair}"));
    let rows = run("join-update", &[keyed, keyless], &[]);
    assert_eq!(said(&rows[0]), ("EQ", None), "{rows:?}");
    assert_eq!(said(&rows[1]), ("NEQ", Some("determinacy-a")), "{rows:?}");
}

#[test]
fn a_dry_run_translates_every_goal() {
    let rows = run("dry", &[job("same", SAME), job("guarded", GUARDED)], &["--dry-run"]);
    assert_eq!(rows.iter().map(said).collect::<Vec<_>>(), [("TRANSLATED", None), ("TRANSLATED", None)], "{rows:?}");
}
