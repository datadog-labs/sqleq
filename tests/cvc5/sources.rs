// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! `sqleq-cvc5` asks about the sources of two row slices in a process of its own, which it can
//! end: itself, started on the plan with `--sources` (#562). Sources cvc5 is still reading at
//! their limit then cost the row that limit, and not all its time.

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// The frontend's plan of a pair.
fn plan(pair: &str) -> Value {
    sqleq::lower_sql(pair).unwrap_or_else(|e| panic!("{pair} does not lower: {e}"))
}

/// The driver on `plan`, given on its standard input: its exit status and the row it prints.
fn row(plan: &Value, flags: &[&str]) -> (Option<i32>, Value) {
    row_of(&plan.to_string(), flags)
}

/// [`row`] of a plan's text.
fn row_of(plan: &str, flags: &[&str]) -> (Option<i32>, Value) {
    let mut driver = Command::new(env!("CARGO_BIN_EXE_sqleq-cvc5"))
        .arg("--plan=-")
        .args(flags)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    driver.stdin.take().unwrap().write_all(plan.as_bytes()).unwrap();
    let out = driver.wait_with_output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    let row = serde_json::from_str(&said).unwrap_or_else(|e| panic!("{e}: {said}{}", String::from_utf8_lossy(&out.stderr)));
    (out.status.code(), row)
}

const T: &str = "CREATE TABLE t (id BIGINT PRIMARY KEY, a INT, b TEXT);";

/// The same slice, under keys that leave rows tied, of one source written two ways.
fn written_two_ways() -> Value {
    plan(&format!(
        "{T}
         SELECT s.id FROM (SELECT id, a FROM t WHERE a > 1 ORDER BY a LIMIT 3) AS s WHERE s.a < 9;
         SELECT s.id FROM (SELECT id, a FROM t WHERE a >= 2 ORDER BY a LIMIT 3) AS s WHERE s.a < 9;"
    ))
}

#[test]
fn a_pair_is_proved_over_sources_proved_in_a_process_of_their_own() {
    let (status, row) = row(&written_two_ways(), &["--timeout-ms=60000"]);
    assert_eq!((status, &row["verdict"]), (Some(0), &json!("EQ")), "{row}");
    // The row is the pair's: it says nothing of sources.
    assert!(row.get("sources").is_none() && row.get("literal").is_none(), "{row}");
}

#[test]
fn a_process_asked_about_sources_answers_for_them_and_says_which() {
    let pair = written_two_ways();
    let (status, sources) = row(&pair, &["--sources=0,0", "--timeout-ms=60000"]);
    assert_eq!((status, &sources["verdict"]), (Some(0), &json!("EQ")), "{sources}");
    let print = sources["sources"].as_str().unwrap_or_else(|| panic!("{sources}")).to_string();
    assert!(sources.get("literal").is_none(), "{sources}");

    // The two sources the other way around are another pair, with another print, and its answer
    // is no answer about this one.
    let queries = pair["queries"].as_array().unwrap();
    let mut swapped = pair.clone();
    swapped["queries"] = json!([queries[1], queries[0]]);
    let (_, other) = row(&swapped, &["--sources=0,0", "--timeout-ms=60000"]);
    assert_eq!(other["verdict"], "EQ", "{other}");
    assert_ne!(other["sources"].as_str(), Some(print.as_str()), "{other}");

    // A path that names no two slices is answered by a refusal, and so is a plan that lists
    // goals: the sources are those of one plan.
    let (status, none) = row(&pair, &["--sources=1,0", "--timeout-ms=60000"]);
    assert_eq!((status, &none["verdict"], &none["refused"]), (Some(0), &json!("NOTRANS"), &json!("sources:no two row slices at 1,0")));
    let mut listed = pair.clone();
    listed["goals"] = json!([{ "name": "rows", "role": "claim", "plan": pair }]);
    let (_, goals) = row(&listed, &["--sources=0,0", "--timeout-ms=60000"]);
    assert_eq!((&goals["verdict"], &goals["refused"]), (&json!("NOTRANS"), &json!("sources:the plan lists goals")));
}

/// The two sources are not equivalent, and cvc5 is still preprocessing them at any limit a pair
/// is given (the pair of #514). Asked about in the row's own thread they took the row with them:
/// `HANG`, and the driver's exit. Asked about in a process the driver ends, they are not proved
/// at their limit, half the row's time, and the row is the refusal of a slice with no term.
#[test]
fn sources_cvc5_does_not_finish_reading_cost_their_limit_and_not_the_rows_time() {
    let pair = plan(
        "CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT);
         CREATE TABLE staff (id INTEGER PRIMARY KEY, team INTEGER, name TEXT);
         SELECT s.name FROM (SELECT name FROM staff WHERE team = 1 ORDER BY name LIMIT 2) AS s;
         SELECT s.title FROM (SELECT title FROM team JOIN staff ON team.id = staff.team WHERE team.id = 1
                              ORDER BY title LIMIT 2) AS s;",
    );
    let t0 = Instant::now();
    let (status, row) = row(&pair, &["--timeout-ms=8000"]);
    assert_eq!((status, &row["verdict"], &row["refused"]), (Some(0), &json!("NOTRANS"), &json!("unsupported-sort")), "{row}");
    assert!(t0.elapsed() < Duration::from_millis(8_000), "{:?}", t0.elapsed());
}

#[test]
fn sources_are_asked_about_for_a_plan_alone() {
    let flags = [vec!["--sources=0,0"], vec!["--sources=0,0", "--plan=-", "--bound=2"], vec!["--sources=0", "--plan=-"]];
    for flags in flags {
        let out = Command::new(env!("CARGO_BIN_EXE_sqleq-cvc5")).args(&flags).stdin(Stdio::null()).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{flags:?}");
    }
}

/// A plan of so many projections, one over the other, on both sides: two levels of JSON each.
fn nested(projections: usize) -> String {
    let (open, close) = (r#"{"project":{"source":"#, r#","target":[{"column":0,"type":"INTEGER"}]}}"#);
    let query = format!("{}{}{}", open.repeat(projections), r#"{"scan":0}"#, close.repeat(projections));
    let table = r#"{"name":"t","types":["INTEGER"],"nullable":[true],"key":[]}"#;
    format!(r#"{{"schemas":[{table}],"queries":[{query},{query}]}}"#)
}

/// A process asked about sources is given the plan its asker read, a job's, so a plan given
/// with `--plan` is read as deep as a job's is: past the depth a JSON reader stops at by default,
/// and no further than a plan may go.
#[test]
fn a_plan_is_read_as_deep_as_a_jobs() {
    let (status, read) = row_of(&nested(300), &[]);
    assert_eq!((status, &read["verdict"], &read["literal"]), (Some(0), &json!("EQ"), &json!(true)), "{read}");
    let (status, deep) = row_of(&nested(1_100), &[]);
    assert_eq!((status, &deep["verdict"], &deep["refused"]), (Some(0), &json!("NOTRANS"), &json!("nesting-too-deep")));
}
