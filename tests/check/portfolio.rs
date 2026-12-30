// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! `--portfolio` end to end, over stand-in backends: that they run at once, that the deadline is
//! one deadline and kills what is left, and that the combined verdict decides the exit code.

mod common;

use std::time::Instant;

use common::*;
use serde_json::Value;

struct Portfolio<'a> {
    f: &'a Fakes,
    env: Vec<(&'a str, String)>,
    /// Ask the QED prover too (`--qed`): it is asked on request, and most cases here are about a
    /// portfolio that holds it.
    qed: bool,
    /// Hand the run a sqleq-cvc5 (`--cvc5-bin`), which a portfolio whose backends are left to the
    /// default then asks. Without it the run is given a `--bin-dir` that holds none, so what it
    /// finds does not depend on what this machine has built.
    cvc5: bool,
}

impl<'a> Portfolio<'a> {
    fn new(f: &'a Fakes) -> Portfolio<'a> {
        let mut p = Portfolio { f, env: Vec::new(), qed: true, cvc5: true };
        p.set("FAKE_ARGV", &f.argv_log.to_string_lossy());
        p.set("FAKE_QED", "no-proof").set("FAKE_SS", "NEQ").set("FAKE_FUZZ", "NO-COUNTEREXAMPLE");
        p.set("FAKE_CVC5", "UNKNOWN");
        p
    }

    /// The portfolio as it is when nothing is added to it: no `--qed`.
    fn plain(f: &'a Fakes) -> Portfolio<'a> {
        let mut p = Portfolio::new(f);
        p.qed = false;
        p
    }

    fn set(&mut self, k: &'a str, v: &str) -> &mut Self {
        self.env.retain(|(x, _)| *x != k);
        self.env.push((k, v.to_string()));
        self
    }

    fn run(&self, extra: &[&str]) -> Ran {
        let f = self.f;
        let mut argv: Vec<String> = vec![s("--portfolio"), s("-j"), s("1")];
        // A case that names its backends names them all: `--qed` would add one to the list.
        if self.qed && !extra.contains(&"--axes") {
            argv.push(s("--qed"));
        }
        for (flag, bin) in [
            ("--frontend", &f.frontend),
            ("--prover", &f.prover),
            ("--sqleq-solver-bin", &f.solver),
            ("--fuzz-bin", &f.fuzz),
            ("--lean-bin", &f.lean),
        ] {
            argv.extend([s(flag), bin.to_string_lossy().into_owned()]);
        }
        if self.cvc5 {
            argv.extend([s("--cvc5-bin"), f.cvc5.to_string_lossy().into_owned()]);
        } else {
            // Every other binary is named by its flag, so the directory only says where
            // sqleq-cvc5 is not.
            let none = f.path().join("no-cvc5");
            std::fs::create_dir_all(&none).unwrap();
            argv.extend([s("--bin-dir"), none.to_string_lossy().into_owned()]);
        }
        argv.extend(extra.iter().map(|x| s(x)));
        argv.push(f.case.to_string_lossy().into_owned());
        let env: Vec<(&str, &str)> = self.env.iter().map(|(k, v)| (*k, v.as_str())).collect();
        run(f.path(), &argv, &env)
    }

    /// Run with `--json`, and return the one case's record.
    fn case(&self, extra: &[&str]) -> (Ran, Value) {
        let out = self.f.path().join("out.json");
        let mut a: Vec<&str> = extra.to_vec();
        let o = out.to_string_lossy().into_owned();
        a.extend(["--json", &o]);
        let ran = self.run(&a);
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap_or_default()).unwrap_or(Value::Null);
        let case = v["cases"][0].clone();
        (ran, case)
    }
}

fn verdict(case: &Value) -> &str {
    case["portfolio"]["verdict"].as_str().unwrap_or("-")
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect()
}

fn setup() -> Fakes {
    let f = Fakes::new();
    std::fs::write(&f.case, pair(&EQ_OK, &[])).unwrap();
    f
}

#[test]
fn the_backends_run_at_once() {
    let f = setup();
    let mut p = Portfolio::new(&f);
    p.set("FAKE_QED_SLEEP", "3").set("FAKE_SS_SLEEP", "3").set("FAKE_FUZZ_SLEEP", "3");
    let t0 = Instant::now();
    let (ran, case) = p.case(&["--expect", "report-only"]);
    let wall = t0.elapsed().as_secs_f64();
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    assert_eq!(verdict(&case), "undecided");
    // Three 3s backends one after another take 9s, and any two of them back to back 6s, so under 6s
    // all three overlapped. That leaves 3s for everything else the run does, which is what keeps a
    // loaded machine from failing it.
    assert!(wall < 6.0, "the backends did not all run at once: {wall:.2}s");
    let done = case["portfolio"]["done"].as_object().unwrap();
    for axis in ["frontend", "qed", "sqleq-solver", "fuzz"] {
        assert!(done.contains_key(axis), "{axis} has no answer time: {done:?}");
    }
}

#[test]
fn the_deadline_is_shared_and_kills_what_is_left() {
    let f = setup();
    let pids = f.path().join("pids");
    let mut p = Portfolio::new(&f);
    p.set("FAKE_QED_SLEEP", "30").set("FAKE_SS", "EQ").set("FAKE_PIDS", &pids.to_string_lossy());
    let t0 = Instant::now();
    // A 3s deadline, generous enough for the fakes that do answer to answer on a loaded machine; the
    // prover sleeps 30s, so finishing in under 15s still says the deadline cut it off.
    let (ran, case) = p.case(&["-t", "3", "--no-retry"]);
    assert!(t0.elapsed().as_secs_f64() < 15.0, "the run outlived its deadline");
    // sqleq-solver's proof decides the case even though the prover never answered.
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    assert_eq!(verdict(&case), "equivalent");
    assert_eq!(strings(&case["portfolio"]["by"]), ["sqleq-solver"]);
    assert_eq!(strings(&case["portfolio"]["pending"]), ["qed"]);
    assert_eq!(case["status"], "timeout");
    let pid: i32 = std::fs::read_to_string(&pids).unwrap().trim().parse().unwrap();
    // Running, as opposed to gone or a zombie. Polled for a while rather than checked once after a
    // fixed pause, so a slow reap on a loaded machine is not a failure; a prover the deadline did
    // not kill keeps sleeping through the whole wait and still fails.
    let alive = || {
        std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .map(|s| s.rsplit(')').next().and_then(|t| t.split_whitespace().next()) != Some("Z"))
            .unwrap_or(false)
    };
    let until = Instant::now() + std::time::Duration::from_secs(5);
    while alive() && Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(!alive(), "the prover ({pid}) outlived the deadline");
}

#[test]
fn nothing_decisive_by_the_deadline_is_a_timeout() {
    let f = setup();
    let mut p = Portfolio::new(&f);
    p.set("FAKE_QED_SLEEP", "30").set("FAKE_SS_SLEEP", "30");
    // 3s, not less: the frontend and the fuzz fake must still answer inside it for `pending` to be
    // exactly the two that sleep.
    let (ran, case) = p.case(&["-t", "3", "--no-retry", "--expect", "report-only"]);
    assert_eq!(ran.code, 0);
    assert_eq!(verdict(&case), "timeout");
    assert_eq!(strings(&case["portfolio"]["pending"]), ["qed", "sqleq-solver"]);
    assert!(ran.out.contains("cut off"), "{}", ran.out);
}

#[test]
fn a_proof_and_a_counterexample_are_an_alarm_that_fails_every_policy() {
    let f = setup();
    let mut p = Portfolio::new(&f);
    p.set("FAKE_QED", "proved").set("FAKE_FUZZ", "NOT-EQUIVALENT");
    let (ran, case) = p.case(&["--expect", "report-only"]);
    assert_eq!(verdict(&case), "alarm");
    assert_eq!(ran.code, 1, "an alarm fails even a report-only run");
    assert!(ran.out.contains("ALARM"), "{}", ran.out);
    assert_eq!(p.run(&["--expect", "equivalent"]).code, 1);
}

#[test]
fn a_counterexample_is_not_equivalent() {
    let f = setup();
    let mut p = Portfolio::new(&f);
    p.set("FAKE_FUZZ", "NOT-EQUIVALENT");
    let (ran, case) = p.case(&["--expect", "report-only"]);
    assert_eq!((ran.code, verdict(&case)), (0, "not-equivalent"));
    assert_eq!(strings(&case["portfolio"]["by"]), ["fuzz"]);
    assert_eq!(p.run(&[]).code, 1, "--expect equivalent fails on it");
}

#[test]
fn either_prover_satisfies_expect_equivalent() {
    let f = setup();
    let mut p = Portfolio::new(&f);
    p.set("FAKE_SS", "EQ");
    let (ran, case) = p.case(&[]);
    assert_eq!((ran.code, verdict(&case)), (0, "equivalent"), "{}{}", ran.out, ran.err);
    p.set("FAKE_SS", "NEQ").set("FAKE_QED", "proved");
    assert_eq!(p.run(&[]).code, 0);
    p.set("FAKE_QED", "no-proof");
    assert_eq!(p.run(&[]).code, 1, "no proof, no pass");
}

#[test]
fn a_gather_proof_is_its_own_verdict_and_not_equivalent_enough() {
    let f = setup();
    let mut p = Portfolio::new(&f);
    p.set("FAKE_LEAN", "proved-gather");
    let (ran, case) = p.case(&["--axes", "lean"]);
    assert_eq!(verdict(&case), "equivalent-gather");
    assert_eq!(ran.code, 1, "--expect equivalent is a claim under index binding");
    assert!(!f.argv_log.exists(), "the Lean axis alone needs no frontend");
}

#[test]
fn a_gather_counterexample_to_a_gather_proof_is_an_alarm() {
    let f = setup();
    let mut p = Portfolio::new(&f);
    p.set("FAKE_LEAN", "proved-gather").set("FAKE_FUZZ", "NOT-EQUIVALENT-GATHER");
    let (ran, case) = p.case(&["--axes", "fuzz,lean", "--expect", "report-only"]);
    assert_eq!(verdict(&case), "alarm");
    // In the order the two answered.
    let mut by = strings(&case["portfolio"]["by"]);
    by.sort();
    assert_eq!(by, ["fuzz", "lean"]);
    assert_eq!(ran.code, 1, "an alarm fails even a report-only run");
    // Without the proof it is a refutation under the gather rule, its own verdict.
    p.set("FAKE_LEAN", "unsupported");
    let (ran, case) = p.case(&["--axes", "fuzz,lean", "--expect", "report-only"]);
    assert_eq!((ran.code, verdict(&case)), (0, "not-equivalent-gather"), "{}{}", ran.out, ran.err);
    let out: Value =
        serde_json::from_str(&std::fs::read_to_string(f.path().join("out.json")).unwrap()).unwrap();
    assert_eq!(out["meta"]["portfolio"]["counts"]["not-equivalent-gather"], 1);
}

#[test]
fn a_case_left_undecided_by_the_deadline_is_retried_serially() {
    let f = setup();
    let once = f.path().join("slept");
    let mut p = Portfolio::new(&f);
    p.set("FAKE_QED", "proved").set("FAKE_QED_ONCE", &once.to_string_lossy());
    // The first attempt sleeps 30s and misses any deadline; the retry has the same 3s, enough for the
    // frontend and the prover fake to answer on a loaded machine.
    let (ran, case) = p.case(&["-t", "3"]);
    assert_eq!((ran.code, verdict(&case)), (0, "equivalent"), "{}{}", ran.out, ran.err);
    assert_eq!(case["portfolio"]["retried"], true);
    assert!(ran.out.contains("re-running 1 undecided case(s)"), "{}", ran.out);
}

#[test]
fn the_reports_carry_the_verdict() {
    let f = setup();
    let mut p = Portfolio::new(&f);
    p.set("FAKE_SS", "EQ");
    let out = f.path().join("out.json");
    let csv = f.path().join("out.csv");
    let ran = p.run(&["--json", &out.to_string_lossy(), "--csv", &csv.to_string_lossy()]);
    assert_eq!(ran.code, 0);
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(v["meta"]["portfolio"]["counts"]["equivalent"], 1);
    assert_eq!(strings(&v["meta"]["portfolio"]["backends"]), ["fuzz", "qed", "sqleq-solver", "cvc5"]);
    let text = std::fs::read_to_string(&csv).unwrap();
    let header = text.lines().next().unwrap();
    // The cvc5 axis's columns follow: this portfolio found a sqleq-cvc5 and asked it.
    assert!(header.ends_with("p_verdict,p_by,p_pending,p_first_s,p_retried,c_bucket,c_verdict,c_ms,c_note"), "{header}");
    assert!(text.lines().nth(1).unwrap().contains(",equivalent,sqleq-solver,"), "{text}");

    // The cvc5 axis's columns come only with the axis, after the portfolio's.
    p.set("FAKE_CVC5", "EQ");
    let ran = p.run(&["--axes", "frontend,sqleq-solver,cvc5", "--csv", &csv.to_string_lossy()]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let text = std::fs::read_to_string(&csv).unwrap();
    let header = text.lines().next().unwrap();
    assert!(header.ends_with("p_retried,c_bucket,c_verdict,c_ms,c_note"), "{header}");
}

#[test]
fn a_run_without_the_portfolio_writes_no_portfolio_fields() {
    let f = setup();
    let p = Portfolio::new(&f);
    let out = f.path().join("plain.json");
    let argv: Vec<String> = [
        "--expect",
        "report-only",
        "--frontend",
        &f.frontend.to_string_lossy(),
        "--prover",
        &f.prover.to_string_lossy(),
        // A plain run asks sqleq-solver by default; CI's frontend job builds none.
        "--sqleq-solver-bin",
        &f.solver.to_string_lossy(),
        "--json",
        &out.to_string_lossy(),
        &f.case.to_string_lossy(),
    ]
    .iter()
    .map(|x| s(x))
    .collect();
    let env: Vec<(&str, &str)> = p.env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    assert_eq!(run(f.path(), &argv, &env).code, 0);
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert!(v["meta"].get("portfolio").is_none() && v["cases"][0].get("portfolio").is_none());
}

#[test]
fn what_a_portfolio_cannot_be_combined_with_is_a_setup_error() {
    let f = setup();
    let p = Portfolio::new(&f);
    for extra in [
        vec!["--expect", "pinned"],
        vec!["--expect", "pinned", "--bless"],
        vec!["--axes", "frontend"],
    ] {
        let ran = p.run(&extra);
        assert_eq!(ran.code, 2, "{extra:?}: {}{}", ran.out, ran.err);
    }
}

/// A pair the frontend refuses, but whose two sides normalize to one query, is settled all the same:
/// the frontend's `reflexive` is the evidence, with no plan and no prover. A counterexample against
/// it is an alarm, and a refusal without it decides nothing.
#[test]
fn a_refused_pair_whose_sides_are_one_query_is_equivalent() {
    let f = setup();
    let mut p = Portfolio::new(&f);
    p.set("FAKE_FE_STATUS", "reflexive").set("FAKE_FE_NOTE", sqleq::REFLEXIVE_NOTE);
    let (ran, c) = p.case(&["--expect", "report-only"]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    assert_eq!(c["reflexive"], true, "{c}");
    assert_eq!((verdict(&c), strings(&c["portfolio"]["by"])), ("equivalent", vec![s("frontend")]));
    assert_eq!(p.run(&["--expect", "equivalent"]).code, 0, "an equivalent case passes --expect equivalent");
    // The summary says what settled it, and keeps it out of `capability`: its two sides differ in
    // text alone, which is not what that figure measures.
    assert_eq!(c["trivial"], false, "the capability check below is vacuous unless the texts differ");
    let ran = p.run(&["--expect", "report-only"]);
    let block = ran.out.split_once("Portfolio").map(|(_, b)| b).unwrap_or_default();
    assert!(block.contains("reflexivity alone 1"), "{}", ran.out);
    assert!(!block.contains("capability"), "{}", ran.out);

    p.set("FAKE_FUZZ", "NOT-EQUIVALENT");
    let (ran, c) = p.case(&["--expect", "report-only"]);
    assert_eq!((verdict(&c), ran.code), ("alarm", 1));

    p.set("FAKE_FUZZ", "NO-COUNTEREXAMPLE").set("FAKE_FE_STATUS", "refuse");
    let (_, c) = p.case(&["--expect", "report-only"]);
    assert!(c.get("reflexive").is_none(), "{c}");
    assert_eq!(verdict(&c), "undecided");
}


/// A pair in which a query ends in an `ORDER BY` the frontend does not show the same on both
/// sides (#474): a proof of it is of the rows, the verdict says so, and it is not `equivalent`
/// enough for the default policy. A counterexample in the rows is still an alarm against it, and
/// `--order ignore` gives the verdict of before.
#[test]
fn a_proof_of_the_rows_alone_is_its_own_verdict_and_not_equivalent_enough() {
    let f = setup();
    let mut p = Portfolio::new(&f);
    p.set("FAKE_FE_ORDER", DIFFERS).set("FAKE_SS", "EQ");
    p.set("FAKE_FUZZ", "NO-COUNTEREXAMPLE-UNORDERED").set("FAKE_FUZZ_ORDER", "differs");
    let (ran, c) = p.case(&["--expect", "report-only"]);
    assert_eq!((ran.code, verdict(&c)), (0, "equivalent-unordered"), "{}{}", ran.out, ran.err);
    assert_eq!(c["s_bucket"], "proved-unordered", "{c}");
    assert_eq!(c["f_verdict"], "no-counterexample-unordered", "{c}");
    assert_eq!(c["order"], serde_json::json!({"finding": "unordered", "reason": "differs"}), "{c}");
    assert_eq!(c["f_raw"]["order"], c["order"], "the fuzzer's own finding\n{c}");
    assert_eq!(strings(&c["portfolio"]["by"]), ["sqleq-solver"]);
    // Decided, so not re-run; and counted on its own, not as undecided.
    assert_eq!(c["portfolio"]["retried"], false, "{c}");
    let block = ran.out.split_once("Portfolio").map(|(_, b)| b).unwrap_or_default();
    assert!(block.contains("equivalent-unordered"), "{}", ran.out);
    assert!(block.contains("--order ignore"), "the note says what the word means\n{}", ran.out);
    // The default policy fails on it.
    let ran = p.run(&[]);
    assert_eq!(ran.code, 1, "{}{}", ran.out, ran.err);

    // The QED prover's proof is of the rows too.
    p.set("FAKE_SS", "NEQ").set("FAKE_QED", "proved");
    let (ran, c) = p.case(&[]);
    assert_eq!((ran.code, verdict(&c)), (1, "equivalent-unordered"), "{}{}", ran.out, ran.err);
    assert_eq!(c["status"], "provable-unordered", "{c}");

    // The rows are still claimed: a counterexample beside the proof is an alarm.
    p.set("FAKE_FUZZ", "NOT-EQUIVALENT").set("FAKE_FUZZ_ORDER", "");
    let (ran, c) = p.case(&["--expect", "report-only"]);
    assert_eq!((ran.code, verdict(&c)), (1, "alarm"), "{}{}", ran.out, ran.err);

    // The same rows as two lists, on an instance the fuzzer found: not one query for the other,
    // and no contradiction of a proof of the rows.
    p.set("FAKE_FUZZ", "NOT-EQUIVALENT-ORDER").set("FAKE_FUZZ_ORDER", "differs");
    let (ran, c) = p.case(&["--expect", "report-only"]);
    assert_eq!((ran.code, verdict(&c)), (0, "not-equivalent"), "{}{}", ran.out, ran.err);
    assert_eq!(c["f_verdict"], "counterexample-order", "{c}");
    assert_eq!(c["f_raw"]["order"], c["order"], "the fuzzer's own finding\n{c}");
    assert_eq!(strings(&c["portfolio"]["by"]), ["fuzz"]);
    assert_eq!(p.run(&[]).code, 1, "not equivalent enough for the default policy");

    // `--order ignore`: the finding is not read, the fuzzer is told not to state one, and the
    // words and the exit code are those of before.
    p.set("FAKE_FUZZ_ORDER", "");
    let log = f.path().join("fuzz.argv");
    p.set("FAKE_FUZZ", "NO-COUNTEREXAMPLE").set("FAKE_FUZZ_ARGV", &log.to_string_lossy());
    let (ran, c) = p.case(&["--order", "ignore"]);
    assert_eq!((ran.code, verdict(&c)), (0, "equivalent"), "{}{}", ran.out, ran.err);
    assert_eq!(c["status"], "provable", "{c}");
    assert!(c.get("order").is_none(), "{c}");
    let argv = std::fs::read_to_string(&log).unwrap_or_default();
    assert!(argv.lines().last().is_some_and(|l| l.contains("--order ignore")), "{argv}");
    // Asked to compare, the fuzzer is passed nothing: `compare` is its default.
    p.run(&["--expect", "report-only"]);
    let argv = std::fs::read_to_string(&log).unwrap_or_default();
    assert!(argv.lines().last().is_some_and(|l| !l.contains("--order")), "{argv}");
}

/// The frontend shows the two results ordered alike, or neither query ends in an `ORDER BY`: every
/// word is the one of before.
#[test]
fn a_pair_ordered_alike_is_equivalent_as_before() {
    let f = setup();
    let mut p = Portfolio::new(&f);
    p.set("FAKE_FE_ORDER", r#"{"finding": "same"}"#).set("FAKE_SS", "EQ");
    let (ran, c) = p.case(&[]);
    assert_eq!((ran.code, verdict(&c)), (0, "equivalent"), "{}{}", ran.out, ran.err);
    assert_eq!(c["s_bucket"], "proved", "{c}");
    assert_eq!(c["order"], serde_json::json!({"finding": "same"}), "{c}");
    assert!(!ran.out.contains("unordered"), "{}", ran.out);

    // The fuzzer reads the two lists all the same, and one that breaks the other's ordering
    // contradicts the proof: it is of the rows and of their order.
    p.set("FAKE_FUZZ", "NOT-EQUIVALENT-ORDER").set("FAKE_FUZZ_ORDER", "same");
    let (ran, c) = p.case(&["--expect", "report-only"]);
    assert_eq!((ran.code, verdict(&c)), (1, "alarm"), "{}{}", ran.out, ran.err);
    assert_eq!(c["f_verdict"], "counterexample-order", "{c}");
    assert_eq!(c["f_raw"]["order"], serde_json::json!({"finding": "same"}), "{c}");
    assert_eq!(strings(&c["portfolio"]["by"]), ["fuzz", "sqleq-solver"]);
}

/// A refused pair whose two sides are one query but for the `ORDER BY` each ends in: the frontend
/// says so beside its reflexive note, and its answer is of the rows.
#[test]
fn a_refused_pair_that_is_one_query_in_two_orders_is_equivalent_unordered() {
    let f = setup();
    let mut p = Portfolio::new(&f);
    let note = format!("{}\norder: unordered (differs)", sqleq::REFLEXIVE_NOTE);
    p.set("FAKE_FE_STATUS", "reflexive").set("FAKE_FE_NOTE", &note);
    let (ran, c) = p.case(&["--expect", "report-only"]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    assert_eq!(c["reflexive"], true, "{c}");
    assert_eq!(c["order"], serde_json::json!({"finding": "unordered", "reason": "differs"}), "{c}");
    assert_eq!((verdict(&c), strings(&c["portfolio"]["by"])), ("equivalent-unordered", vec![s("frontend")]));
    assert_eq!(p.run(&["--expect", "equivalent"]).code, 1);
    let (ran, c) = p.case(&["--order", "ignore"]);
    assert_eq!((ran.code, verdict(&c)), (0, "equivalent"), "{}{}", ran.out, ran.err);
}


#[test]
fn a_cvc5_model_is_a_candidate_and_contradicts_a_proof() {
    let f = setup();
    let mut p = Portfolio::new(&f);
    p.set("FAKE_CVC5", "NEQ");
    // Alone, a model decides nothing: it refutes the plan, which may lack a constraint the DDL has.
    let (ran, case) = p.case(&["--axes", "qed,cvc5", "--expect", "report-only"]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    assert_eq!(verdict(&case), "undecided");
    assert_eq!(case["c_bucket"], "model");
    assert_eq!(case["c_note"], "t=[(0)]");

    p.set("FAKE_QED", "proved");
    let (ran, case) = p.case(&["--axes", "qed,cvc5", "--expect", "report-only"]);
    assert_eq!(ran.code, 1, "an alarm fails the run");
    assert_eq!(verdict(&case), "alarm");

    // A model under uninterpreted symbols decides nothing.
    p.set("FAKE_QED", "no-proof").set("FAKE_CVC5_INEXACT", "1");
    let (ran, case) = p.case(&["--axes", "qed,cvc5", "--expect", "report-only"]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    assert_eq!(verdict(&case), "undecided");
    assert_eq!(case["c_bucket"], "no-proof");

    // Its proof is a prover's: alone it decides the case, and the verdict says it rests on it.
    p.set("FAKE_CVC5", "EQ").set("FAKE_CVC5_INEXACT", "");
    let (ran, case) = p.case(&["--axes", "qed,cvc5", "--expect", "equivalent"]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    assert_eq!(verdict(&case), "equivalent");
    assert_eq!(strings(&case["portfolio"]["by"]), ["cvc5"]);
    assert_eq!(case["c_bucket"], "proved");

    // So it is a portfolio backend on its own, and against a counterexample its proof is an alarm.
    let (ran, case) = p.case(&["--axes", "cvc5", "--expect", "equivalent"]);
    assert_eq!((ran.code, verdict(&case)), (0, "equivalent"), "{}{}", ran.out, ran.err);
    p.set("FAKE_FUZZ", "NOT-EQUIVALENT");
    let (ran, case) = p.case(&["--axes", "cvc5,fuzz", "--expect", "report-only"]);
    assert_eq!((ran.code, verdict(&case)), (1, "alarm"), "{}{}", ran.out, ran.err);
    assert_eq!(strings(&case["portfolio"]["by"]), ["fuzz", "cvc5"]);

    // The bounded search is none: it proves nothing.
    let (ran, _) = p.case(&["--axes", "cvc5-bounded", "--expect", "report-only"]);
    assert_eq!(ran.code, 2, "{}{}", ran.out, ran.err);
    assert!(ran.err.contains("cvc5-bounded decides nothing on its own"), "{}", ran.err);
}

/// What a portfolio asks when nothing names its backends: the frontend, sqleq-solver and the
/// fuzzer, and cvc5 when a sqleq-cvc5 is there. The QED prover is asked on request, so a run with
/// none installed is no setup error.
#[test]
fn the_default_portfolio_asks_cvc5_when_it_is_found_and_no_qed_prover() {
    let f = setup();
    let meta = |p: &Portfolio, extra: &[&str]| -> (Ran, Value, Value) {
        let (ran, case) = p.case(extra);
        let out: Value =
            serde_json::from_str(&std::fs::read_to_string(f.path().join("out.json")).unwrap()).unwrap();
        (ran, case, out["meta"]["portfolio"].clone())
    };
    // A pair only cvc5 proves is `equivalent`, by cvc5, and passes the default policy.
    let mut p = Portfolio::plain(&f);
    p.set("FAKE_CVC5", "EQ").set("FAKE_QED", "proved");
    let (ran, case, m) = meta(&p, &[]);
    assert_eq!((ran.code, verdict(&case)), (0, "equivalent"), "{}{}", ran.out, ran.err);
    assert_eq!(strings(&case["portfolio"]["by"]), ["cvc5"]);
    assert_eq!(strings(&m["backends"]), ["fuzz", "sqleq-solver", "cvc5"], "no QED prover, however it would answer");
    assert!(m.get("cvc5_not_found").is_none(), "{m}");
    assert!(!ran.err.contains("was not found"), "{}", ran.err);
    assert!(ran.out.contains("proved by     sqleq-solver alone 0 · cvc5 alone 1 · both 0"), "{}", ran.out);

    // Where there is no sqleq-cvc5 the same run goes on without it, and says so: the pair is
    // `undecided`, which the default policy fails.
    p.cvc5 = false;
    let (ran, case, m) = meta(&p, &[]);
    assert_eq!((ran.code, verdict(&case)), (1, "undecided"), "{}{}", ran.out, ran.err);
    assert_eq!(strings(&m["backends"]), ["fuzz", "sqleq-solver"]);
    assert_eq!(m["cvc5_not_found"], true, "{m}");
    assert!(ran.err.contains("note: sqleq-cvc5 was not found, so this portfolio runs without cvc5"), "{}", ran.err);
    assert!(ran.out.contains("without       cvc5"), "{}", ran.out);

    // Naming the axis makes the missing binary the setup error it is everywhere else, and a list
    // of backends is exact: it asks no cvc5, and has nothing to say about one that is missing.
    let (ran, _, _) = meta(&p, &["--cvc5"]);
    assert_eq!(ran.code, 2, "{}{}", ran.out, ran.err);
    let (ran, _, m) = meta(&p, &["--axes", "frontend,sqleq-solver,fuzz", "--expect", "report-only"]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    assert!(m.get("cvc5_not_found").is_none() && !ran.err.contains("was not found"), "{m} {}", ran.err);
    p.cvc5 = true;
    let (_, _, m) = meta(&p, &["--axes", "frontend,sqleq-solver,fuzz", "--expect", "report-only"]);
    assert_eq!(strings(&m["backends"]), ["fuzz", "sqleq-solver"], "a list is exact");

    // `--qed` adds the prover beside them.
    let (ran, case, m) = meta(&p, &["--qed"]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    assert_eq!(strings(&m["backends"]), ["fuzz", "qed", "sqleq-solver", "cvc5"]);
    assert_eq!(strings(&case["portfolio"]["by"]), ["qed", "cvc5"]);
}

/// A pair the frontend lowers under the gather rule: what the provers say of its plan is a
/// cross-check of the family and decides no verdict, alone or beside Lean's proof. It is a claim
/// all the same, and an alarm against a counterexample under the rule or a model of the plan.
#[test]
fn a_proof_of_a_plan_lowered_under_the_gather_rule_decides_nothing_and_can_alarm() {
    let f = setup();
    let mut p = Portfolio::plain(&f);
    p.set("FAKE_FE_BINDING", "gather").set("FAKE_SS", "EQ").set("FAKE_SS_BINDING", "gather");
    p.set("FAKE_CVC5", "EQ").set("FAKE_CVC5_BINDING", "gather");
    p.set("FAKE_FUZZ", "NO-COUNTEREXAMPLE-GATHER").set("FAKE_LEAN", "unsupported");
    // Lean is no backend of a portfolio left to its default.
    let all = ["--expect", "report-only", "--axes", "frontend,fuzz,sqleq-solver,cvc5,lean"];
    let (ran, c) = p.case(&all);
    assert_eq!((ran.code, verdict(&c)), (0, "undecided"), "{}{}", ran.out, ran.err);
    assert_eq!(c["binding"], "gather", "{c}");
    assert_eq!((c["s_bucket"].as_str(), c["c_bucket"].as_str()), (Some("proved-gather"), Some("proved-gather")), "{c}");
    assert!(strings(&c["portfolio"]["by"]).is_empty(), "{c}");
    // Not a failure to retry: every backend answered.
    assert_eq!(c["portfolio"]["retried"], false, "{c}");
    assert_eq!(p.run(&all[2..]).code, 1, "undecided is no pass");

    // Lean's proof under the rule is the verdict, and rests on Lean alone.
    p.set("FAKE_LEAN", "proved-gather");
    let (ran, c) = p.case(&all);
    assert_eq!((ran.code, verdict(&c)), (0, "equivalent-gather"), "{}{}", ran.out, ran.err);
    assert_eq!(strings(&c["portfolio"]["by"]), ["lean"]);

    // A counterexample under the rule contradicts every one of them.
    p.set("FAKE_LEAN", "unsupported").set("FAKE_FUZZ", "NOT-EQUIVALENT-GATHER");
    let (ran, c) = p.case(&all);
    assert_eq!((ran.code, verdict(&c)), (1, "alarm"), "{}{}", ran.out, ran.err);
    let mut by = strings(&c["portfolio"]["by"]);
    by.sort();
    assert_eq!(by, ["cvc5", "fuzz", "sqleq-solver"]);
    // Without their proofs it is the fuzzer's refutation under the rule, as it ever was.
    p.set("FAKE_SS", "NEQ").set("FAKE_CVC5", "UNKNOWN");
    let (ran, c) = p.case(&all);
    assert_eq!((ran.code, verdict(&c)), (0, "not-equivalent-gather"), "{}{}", ran.out, ran.err);

    // A model of the plan against a proof of the plan is an alarm, whatever the plan is of.
    p.set("FAKE_SS", "EQ").set("FAKE_CVC5", "NEQ").set("FAKE_FUZZ", "NO-COUNTEREXAMPLE-GATHER");
    let (ran, c) = p.case(&all);
    assert_eq!((ran.code, verdict(&c)), (1, "alarm"), "{}{}", ran.out, ran.err);
    assert_eq!(c["c_bucket"], "model", "{c}");
    // Alone it decides nothing.
    p.set("FAKE_SS", "NEQ");
    let (ran, c) = p.case(&all);
    assert_eq!((ran.code, verdict(&c)), (0, "undecided"), "{}{}", ran.out, ran.err);

    // A prover that does not echo the binding has claimed nothing of this plan: no alarm either.
    p.set("FAKE_SS", "EQ").set("FAKE_SS_BINDING", "").set("FAKE_CVC5", "UNKNOWN");
    p.set("FAKE_FUZZ", "NOT-EQUIVALENT-GATHER");
    let (ran, c) = p.case(&[&all[..], &["--no-retry"]].concat());
    assert_eq!((ran.code, verdict(&c)), (0, "not-equivalent-gather"), "{}{}", ran.out, ran.err);
    assert_eq!(c["s_bucket"], "error", "{c}");
}

/// Two plans that are one settle a pair with `$N` bound alike, and settle nothing of a pair the
/// plan is of only under the gather rule: the frontend's substitution is what made them one.
#[test]
fn one_plan_twice_under_the_gather_rule_is_not_equivalent() {
    let f = setup();
    let mut p = Portfolio::plain(&f);
    p.set("FAKE_SS", "EQ").set("FAKE_CVC5", "EQ");
    let plan = f.path().join("plan.json");
    let out = f.path().join("plan-out.json");
    let go = |p: &Portfolio, text: &str| {
        std::fs::write(&plan, text).unwrap();
        let mut argv: Vec<String> =
            ["--portfolio", "-j", "1", "--expect", "report-only", "--axes", "frontend,sqleq-solver,cvc5"].iter().map(|x| s(x)).collect();
        for (flag, bin) in
            [("--frontend", &f.frontend), ("--sqleq-solver-bin", &f.solver), ("--cvc5-bin", &f.cvc5), ("--json", &out)]
        {
            argv.extend([s(flag), bin.to_string_lossy().into_owned()]);
        }
        argv.push(plan.to_string_lossy().into_owned());
        let env: Vec<(&str, &str)> = p.env.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let ran = run(f.path(), &argv, &env);
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap_or_default()).unwrap_or(Value::Null);
        (ran, v["cases"][0].clone())
    };
    let same = |binding: &str| format!(r#"{{"schemas": [], "queries": [{{"scan": 0}}, {{"scan": 0}}]{binding}}}"#);
    let (ran, c) = go(&p, &same(""));
    assert_eq!((ran.code, verdict(&c)), (0, "equivalent"), "{}{}", ran.out, ran.err);
    p.set("FAKE_SS_BINDING", "gather").set("FAKE_CVC5_BINDING", "gather");
    let (ran, c) = go(&p, &same(r#", "binding": "gather""#));
    assert_eq!((ran.code, verdict(&c)), (0, "undecided"), "{}{}", ran.out, ran.err);
    assert_eq!((c["s_bucket"].as_str(), c["c_bucket"].as_str()), (Some("proved-gather"), Some("proved-gather")), "{c}");
    assert_eq!(c["trivial"], true, "the two plans are one\n{c}");
}
