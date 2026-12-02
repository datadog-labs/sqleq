// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! Runs the bounded refuter ([`sqleq::solver::bounded`]) over a job file and prints one JSON line
//! per row whose two plans differ:
//!
//! * `model`: an instance on which the two translated terms differ, and the evaluator
//!   ([`sqleq::solver::eval`]) gives them the multiplicities the model does;
//! * `candidate`: an instance that rests on what the model chose for an uninterpreted function (or
//!   another reason listed under `inexact`), so nothing here can replay it;
//! * `unreplayed`: an exact instance the evaluator gave up on (its budget, on a wide grouped
//!   subquery), with the reason;
//! * `unconfirmed`: an exact instance on which the evaluator does not give the model's
//!   multiplicities: the encoding and the evaluator read the terms differently, which is a bug in
//!   one of them;
//! * `bounded-eq`: no instance with at most `bound` distinct rows per table;
//! * `unknown`: the search did not finish, with the reason;
//! * `skipped`: the row has no plan pair, or its terms are too large to try.
//!
//! Usage: `cargo run --release --example bounded_check -- <jobs.jsonl> [<bound> [<timeout ms>
//! [terms] [no-null-parameters]]]`. With `terms`, a record that has an instance also carries the
//! two terms and the term of each symbol the instance gives a value: what is needed to see why an
//! instance is `unconfirmed`. With `no-null-parameters`, no instance binds a parameter to NULL.
//! Exits 1 when any row is `unconfirmed`.

use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::time::Instant;

use serde_json::{json, Value};
use sqleq::solver::bounded::{refute, Config, Outcome};
use sqleq::solver::ir::Input;
use sqleq::solver::opaque;
use sqleq::solver::translate::{translate_input, Query, OUT_VAR_ID};
use sqleq::solver::uterm::{PredKind, UConst, UTerm, UVar};

const MAX_TREE: usize = 50_000;

fn var(v: &UVar) -> String {
    match v {
        UVar::Base(id) if *id == OUT_VAR_ID => "out".to_string(),
        UVar::Base(id) => format!("t{id}"),
        UVar::Proj { index, base } => format!("{}.{index}", var(base)),
    }
}

/// A term on one line.
fn term(t: &UTerm) -> String {
    let list = |ts: &[UTerm]| ts.iter().map(term).collect::<Vec<_>>().join(", ");
    let join = |ts: &[std::rc::Rc<UTerm>], op: &str| ts.iter().map(|t| term(t)).collect::<Vec<_>>().join(op);
    match t {
        UTerm::Const(UConst::Int(n)) => n.to_string(),
        UTerm::Const(UConst::Decimal(d)) => format!("{d}d"),
        UTerm::Const(UConst::Str(s)) => format!("{s:?}"),
        UTerm::Const(UConst::Null) => "NULL".to_string(),
        UTerm::Var(v) => var(v),
        UTerm::Table { name, var: v } => format!("{name}({})", var(v)),
        UTerm::Pred { kind, args } => {
            let op = match kind {
                PredKind::Eq => "=".to_string(),
                PredKind::Ne => "<>".to_string(),
                PredKind::Lt(o) => format!("<{o:?}"),
                PredKind::Le(o) => format!("<={o:?}"),
                PredKind::Gt(o) => format!(">{o:?}"),
                PredKind::Ge(o) => format!(">={o:?}"),
            };
            format!("[{} {op} {}]", term(&args[0]), term(&args[1]))
        }
        UTerm::Func { name, args } => format!("{name}({})", list(args)),
        UTerm::Add(ts) => format!("({})", join(ts, " + ")),
        UTerm::Mul(ts) => format!("({})", join(ts, " * ")),
        UTerm::Squash(c) => format!("||{}||", term(c)),
        UTerm::Neg(c) => format!("not({})", term(c)),
        UTerm::Sum { vars, body } => format!("sum {} {{{}}}", vars.iter().map(var).collect::<Vec<_>>().join(" "), term(body)),
    }
}

fn show(c: &UConst) -> Value {
    match c {
        UConst::Int(n) => json!(n),
        UConst::Str(s) => json!(s),
        UConst::Decimal(d) => json!({ "decimal": d }),
        UConst::Null => Value::Null,
    }
}

/// The two sides as the refuter translates them: as they stand, or abstracted when that fails.
fn sides(input: &Input) -> Option<[Query; 2]> {
    translate_input(input).ok().or_else(|| translate_input(&opaque::abstract_opaque(input, opaque::MAX_DEPTH)?).ok())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let Some(path) = args.get(1) else {
        eprintln!("usage: bounded_check <jobs.jsonl> [<bound>] [<timeout ms>]");
        std::process::exit(2);
    };
    let mut cfg = Config::default();
    if let Some(bound) = args.get(2).and_then(|b| b.parse().ok()) {
        cfg.bound = bound;
    }
    if let Some(ms) = args.get(3).and_then(|t| t.parse().ok()) {
        cfg.timeout_ms = ms;
    }
    let flags = args.get(4..).unwrap_or(&[]);
    let with_terms = flags.iter().any(|a| a == "terms");
    cfg.null_parameters = !flags.iter().any(|a| a == "no-null-parameters");
    let reader = std::io::BufReader::new(std::fs::File::open(path).expect("open jobs"));
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let mut tally: BTreeMap<&'static str, usize> = BTreeMap::new();

    for line in reader.lines() {
        let line = line.expect("read");
        let mut de = serde_json::Deserializer::from_str(&line);
        de.disable_recursion_limit();
        let row: Value = serde::de::Deserialize::deserialize(&mut de).expect("json");
        let name = row["name"].as_str().unwrap_or("").to_string();
        let ir = &row["ir"];
        if ir.is_null() || ir["queries"][0] == ir["queries"][1] {
            continue;
        }
        let started = Instant::now();
        let mut record = json!({ "name": name });
        let outcome: &'static str = match Input::parse(ir).ok().and_then(|input| sides(&input).map(|q| (input, q))) {
            None => {
                record["why"] = json!("not translated");
                "skipped"
            }
            Some((_, queries)) if queries.iter().any(|q| q.term.tree_size(MAX_TREE + 1) > MAX_TREE) => {
                record["why"] = json!("terms too large");
                "skipped"
            }
            Some((input, queries)) => {
                let report = refute(&input, &cfg);
                record["bound"] = json!(report.bound);
                match report.outcome {
                    Outcome::NoModel => "bounded-eq",
                    Outcome::Unknown(why) => {
                        record["why"] = json!(why);
                        "unknown"
                    }
                    Outcome::Model(m) => {
                        let tables: BTreeMap<&String, Vec<Value>> = m
                            .tables
                            .iter()
                            .map(|(t, rows)| (t, rows.iter().map(|(r, n)| json!({ "row": r.iter().map(show).collect::<Vec<_>>(), "times": n })).collect()))
                            .collect();
                        record["instance"] = json!({
                            "tables": tables,
                            "out": m.out.iter().map(show).collect::<Vec<_>>(),
                            "symbols": m.symbols.iter().map(|(_, v)| show(v)).collect::<Vec<_>>(),
                        });
                        record["counts"] = json!(m.counts);
                        record["inexact"] = json!(m.inexact);
                        if with_terms {
                            record["terms"] = json!(queries.iter().map(|q| term(&q.term)).collect::<Vec<_>>());
                            record["symbol_terms"] = json!(m.symbols.iter().map(|(s, _)| term(s)).collect::<Vec<_>>());
                            record["computed"] = json!(m.computed.iter().map(show).collect::<Vec<_>>());
                        }
                        if !m.inexact.is_empty() {
                            "candidate"
                        } else {
                            match m.replay(&queries) {
                                Ok(counts) if counts == m.counts => "model",
                                Ok(counts) => {
                                    record["replay"] = json!(counts);
                                    "unconfirmed"
                                }
                                Err(why) => {
                                    record["replay"] = json!(why);
                                    "unreplayed"
                                }
                            }
                        }
                    }
                }
            }
        };
        record["outcome"] = json!(outcome);
        record["ms"] = json!(started.elapsed().as_millis() as u64);
        *tally.entry(outcome).or_default() += 1;
        writeln!(out, "{record}").expect("write");
    }
    eprintln!("{tally:?}");
    if tally.get("unconfirmed").is_some_and(|n| *n > 0) {
        std::process::exit(1);
    }
}
