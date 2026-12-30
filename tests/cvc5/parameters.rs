// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! `sqleq-cvc5` on a pair with parameters (#510): a model says what each is bound to, and is exact
//! where the parameters are the only symbols the encoding does not interpret and each can be bound
//! to its value.

use std::path::PathBuf;
use std::process::Command;

use serde_json::{json, Value};
use sqleq::{lower_with, CatalogSource};

const DDL: &str = "CREATE TABLE t (id INT PRIMARY KEY, a INT, small SMALLINT, price NUMERIC(5,2), at TIME);";

/// The driver's rows for a pair as the frontend lowers it.
fn rows(test: &str, pair: &str) -> [Value; 2] {
    let plan = lower_with(&format!("{DDL}\n{pair}"), CatalogSource::InferredSeeded)
        .unwrap_or_else(|e| panic!("{pair} does not lower: {e}"));
    rows_of_plan(test, plan)
}

/// The driver's rows for a plan, asked for any model and for a small one.
fn rows_of_plan(test: &str, plan: Value) -> [Value; 2] {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("cvc5-parameters-{test}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("job.jsonl");
    std::fs::write(&input, json!({ "name": test, "ir": plan }).to_string() + "\n").unwrap();
    let answers = [&[][..], &["--bound=1"][..]].map(|flags| {
        let output = dir.join(format!("result-{}.jsonl", flags.len()));
        let _ = std::fs::remove_file(&output);
        let out = Command::new(env!("CARGO_BIN_EXE_sqleq-cvc5"))
            .arg(&input)
            .arg(&output)
            .arg("--timeout-ms=60000")
            .args(flags)
            .output()
            .unwrap();
        // 3 where the search for another value ran on, with the row written.
        assert!(matches!(out.status.code(), Some(0 | 3)), "{}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_str(std::fs::read_to_string(&output).unwrap().trim()).unwrap()
    });
    std::fs::remove_dir_all(&dir).unwrap();
    answers
}

/// The value of `$1` in a row's model, `None` for NULL.
fn first(row: &Value) -> Option<&str> {
    assert_eq!(row["model"]["parameters"][0]["name"], "$1", "{row}");
    let value = row["model"]["parameters"][0].get("value").unwrap_or_else(|| panic!("no value: {row}"));
    assert!(value.is_string() || value.is_null(), "{row}");
    value.as_str()
}

/// The two differ only where `$1` is the `a` of the row, so a database alone does not refute them.
#[test]
fn a_model_binds_the_parameter_that_tells_the_queries_apart() {
    for row in rows("edge", "SELECT id FROM t WHERE a > $1 AND a = 7; SELECT id FROM t WHERE a >= $1 AND a = 7;") {
        assert_eq!(row["model_exact"], json!(true), "{row}");
        assert_eq!(row["model"]["parameters"], json!([{ "name": "$1", "value": "7" }]), "{row}");
        assert!(row["counterexample"].as_str().unwrap().ends_with(")]; $1=7"), "{row}");
    }
}

#[test]
fn a_parameter_may_be_bound_to_null() {
    let optional = "SELECT id FROM t WHERE a = $1; SELECT id FROM t WHERE ($1::int IS NULL OR a = $1);";
    for row in rows("null", optional) {
        assert_eq!(row["model_exact"], json!(true), "{row}");
        assert_eq!(first(&row), None, "{row}");
        assert_eq!(row["model"]["parameters"][0], json!({ "name": "$1", "value": null }), "{row}");
        assert!(row["counterexample"].as_str().unwrap().ends_with("; $1=NULL"), "{row}");
    }
}

/// By number and not by spelling, `$2` before `$10`; and with no table there is nothing to divide
/// them from.
#[test]
fn parameters_are_written_in_the_order_of_their_numbers() {
    for row in rows("order", "SELECT CASE WHEN $10::int = 4 AND $2::int = 3 THEN 1 ELSE 2 END; SELECT 2;") {
        assert_eq!(row["model_exact"], json!(true), "{row}");
        let bound = json!([{ "name": "$2", "value": "3" }, { "name": "$10", "value": "4" }]);
        assert_eq!(row["model"]["parameters"], bound, "{row}");
        assert_eq!(row["counterexample"], "$2=3, $10=4", "{row}");
    }
}

/// Each pair is equivalent on PostgreSQL, which reads `$1` as a `smallint` in the first and as an
/// `integer` in the others, so that the second condition holds of no binding. The plan says `INTEGER`
/// of the first two and `REAL` of the last, and the model has a value for it.
#[test]
fn a_value_the_parameters_type_may_not_hold_leaves_a_candidate() {
    for (pair, above) in [
        ("SELECT id FROM t WHERE small = $1 OR $1 > 32767; SELECT id FROM t WHERE small = $1;", Some(32767)),
        ("SELECT id FROM t WHERE a = $1 OR $1 > 2147483647; SELECT id FROM t WHERE a = $1;", Some(2147483647)),
        ("SELECT id FROM t WHERE a + 0 = $1 OR $1 = 0.5; SELECT id FROM t WHERE a + 0 = $1;", None),
    ] {
        for row in rows("range", pair) {
            let value = first(&row).unwrap();
            assert!(above.map_or(value == "1/2", |most: i64| value.parse::<i64>().unwrap() > most), "{row}");
            assert_eq!(row["verdict"], "NEQ", "{row}");
            assert_eq!(row["model_exact"], json!(false), "{row}");
            let said = format!("with a value its parameter's type may not hold, $1={value}");
            assert_eq!(row["model_inexact"], json!(said), "{row}");
        }
    }
}

#[test]
fn a_numeric_parameter_bound_to_a_whole_number_is_exact() {
    for row in rows("decimal", "SELECT id FROM t WHERE price > $1 AND price = 2; SELECT id FROM t WHERE price >= $1 AND price = 2;") {
        assert_eq!(row["model_exact"], json!(true), "{row}");
        assert_eq!(first(&row), Some("2"), "{row}");
    }
}

/// cvc5's first value is a fraction in the first pair (with `--bound`) and a time before midnight in
/// the second. The pair is asked about again with `$1` held to the values it may have, and there is
/// one. NULL tells only the first pair's queries apart. The driver waits a second for it at most:
/// where a busy machine takes longer, the row says that it waited.
#[test]
fn a_value_that_does_not_fit_is_asked_about_again() {
    for (pair, may_have) in [
        ("SELECT id FROM t WHERE price < $1; SELECT id FROM t WHERE price IS NOT DISTINCT FROM $1;", -32768..=32767),
        ("SELECT id FROM t WHERE at <= $1; SELECT id FROM t WHERE at >= $1;", 0..=86_400),
    ] {
        for row in rows("again", pair) {
            if row["model_exact"] == json!(false) && row["ms"].as_u64().unwrap() >= 500 {
                continue;
            }
            assert_eq!(row["model_exact"], json!(true), "{row}");
            let holds = first(&row).map_or(pair.contains("DISTINCT"), |v| v.parse().is_ok_and(|v: i64| may_have.contains(&v)));
            assert!(holds, "{row}");
        }
    }
}

/// On this pair cvc5 looks for another value until it is stopped. The row has the first answer all
/// the same, within its time limit whatever the grace, and with no limit too.
#[test]
fn a_search_for_another_value_does_not_cost_the_first() {
    let pair = "SELECT id FROM t WHERE $1::int = 40000 OR ($1::int * $1::int = 2 * a * a AND a > 0);
                SELECT id FROM t WHERE false AND a = $1::int;";
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("cvc5-parameters-late-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("job.jsonl");
    let plan = lower_with(&format!("{DDL}\n{pair}"), CatalogSource::InferredSeeded).unwrap();
    std::fs::write(&input, json!({ "name": "late", "ir": plan }).to_string() + "\n").unwrap();
    for (n, flags) in [&["--timeout-ms=6000", "--grace-ms=20000"][..], &[][..], &["--bound=1"][..]].into_iter().enumerate() {
        let output = dir.join(format!("result-{n}.jsonl"));
        let ran = Command::new(env!("CARGO_BIN_EXE_sqleq-cvc5")).args([&input, &output]).args(flags).output().unwrap();
        assert!(matches!(ran.status.code(), Some(0 | 3)), "{ran:?}");
        let row: Value = serde_json::from_str(std::fs::read_to_string(&output).unwrap().trim()).unwrap();
        assert_eq!(row["verdict"], "NEQ", "{row}");
        assert_eq!(row["model_exact"], json!(false), "{row}");
        assert_eq!(first(&row), Some("40000"), "{row}");
        if n == 0 {
            assert!(row["ms"].as_u64().unwrap() <= 6000, "{row}");
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// `QP1` over a filler of another type is another function, which no value of `$1` stands for. The
/// frontend never writes one; a plan from elsewhere may. Over another value it is the same function
/// at another place, whichever is read first.
#[test]
fn a_carrier_over_another_filler_is_no_parameter() {
    let carrier = |value: &str, ty: &str| {
        let filler = json!({ "operator": value, "operand": [], "type": ty });
        json!({ "operator": "QP1", "type": "BOOLEAN", "operand": [filler] })
    };
    let query = |condition: Value| {
        let source = json!({ "filter": { "source": { "scan": 0 }, "condition": condition } });
        json!({ "project": { "source": source, "target": [{ "column": 0, "type": "INTEGER" }] } })
    };
    let never = json!({ "operator": "FALSE", "type": "BOOLEAN", "operand": [] });
    let schema = json!({ "name": "t", "types": ["INTEGER"], "nullable": [false], "key": [[0]] });
    for other in [carrier("0", "VARCHAR"), carrier("1", "INTEGER")] {
        let not = json!({ "operator": "NOT", "type": "BOOLEAN", "operand": [other] });
        let parameter = carrier("0", "INTEGER");
        for operands in [json!([parameter, not]), json!([not, parameter])] {
            let both = json!({ "operator": "AND", "type": "BOOLEAN", "operand": operands });
            let plan = json!({ "schemas": [schema], "queries": [query(both), query(never.clone())] });
            for row in rows_of_plan("filler", plan) {
                assert_eq!(row["verdict"], "NEQ", "{row}");
                assert_eq!(row["model_exact"], json!(false), "{row}");
                assert_eq!(row["model_inexact"], "under uninterpreted symbols", "{row}");
            }
        }
    }
}

/// A function the encoding does not interpret makes the model a candidate, as before, and the
/// candidate says what the parameter is bound to.
#[test]
fn another_uninterpreted_symbol_leaves_a_candidate_with_its_binding() {
    for row in rows("mixed", "SELECT id FROM t WHERE abs(a) = $1; SELECT id FROM t WHERE a = $1;") {
        assert_eq!(row["model_exact"], json!(false), "{row}");
        assert_eq!(row["model_inexact"], "under uninterpreted symbols", "{row}");
        let bound = format!("; $1={}", first(&row).unwrap());
        assert!(row["counterexample"].as_str().unwrap().ends_with(&bound), "{row}");
    }
}

#[test]
fn a_pair_without_parameters_is_written_as_it_was() {
    for row in rows("none", "SELECT id FROM t WHERE a > 5; SELECT id FROM t WHERE a >= 5;") {
        assert_eq!(row["model_exact"], json!(true), "{row}");
        assert_eq!(row["model"].as_object().unwrap().keys().collect::<Vec<_>>(), ["tables"], "{row}");
        assert!(row["counterexample"].as_str().unwrap().ends_with(")]"), "{row}");
    }
}

#[test]
fn an_equivalent_pair_with_a_parameter_has_no_model() {
    let [any, small] = rows("same", "SELECT id FROM t WHERE a = $1 AND small = 2; SELECT id FROM t WHERE 2 = small AND $1 = a;");
    assert_eq!(any["verdict"], "EQ", "{any}");
    assert_eq!(small["verdict"], "BOUNDED", "{small}");
    for row in [any, small] {
        assert!(row.get("model").is_none() && row.get("counterexample").is_none(), "{row}");
    }
}
