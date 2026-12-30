// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The binary end to end, over stand-in backends.
//!
//! The load-bearing tests are the controls: a fake prover that proves a non-equivalent pair must
//! fail the run, with and without `--bless`, and must leave the file alone. A suite whose invariant
//! check had stopped firing would pass every other test here.

mod common;

use std::path::Path;

use common::*;
use sqleq::check::axes::fuzz::Pair;
use sqleq::check::case::Case;

struct Run<'a> {
    f: &'a Fakes,
    ss: &'a str,
    fuzz: &'a str,
}

impl Run<'_> {
    fn main(&self, extra: &[&str], axes: &str) -> Ran {
        self.main_env(extra, axes, &[])
    }

    fn main_env(&self, extra: &[&str], axes: &str, env: &[(&str, &str)]) -> Ran {
        let f = self.f;
        let mut argv: Vec<String> = ["--expect", "pinned", "--axes", axes, "-j", "1"].iter().map(|x| s(x)).collect();
        for (flag, bin) in [
            ("--frontend", &f.frontend),
            ("--sqleq-solver-bin", &f.solver),
            ("--fuzz-bin", &f.fuzz),
            ("--cvc5-bin", &f.cvc5),
        ] {
            argv.extend([s(flag), bin.to_string_lossy().into_owned()]);
        }
        argv.extend(extra.iter().map(|x| s(x)));
        argv.push(f.case.to_string_lossy().into_owned());
        let log = self.f.argv_log.to_string_lossy().into_owned();
        let mut all: Vec<(&str, &str)> = vec![("FAKE_ARGV", &log), ("FAKE_SS", self.ss), ("FAKE_FUZZ", self.fuzz)];
        all.extend_from_slice(env);
        run(f.path(), &argv, &all)
    }

    fn raw(&self, cwd: &Path, argv: &[String]) -> Ran {
        let log = self.f.argv_log.to_string_lossy().into_owned();
        run(cwd, argv, &[("FAKE_ARGV", &log), ("FAKE_SS", self.ss), ("FAKE_FUZZ", self.fuzz)])
    }
}

const FE_CVC5: &str = "frontend,cvc5";

#[test]
fn a_cvc5_model_on_an_equivalent_pair_is_pinned_and_a_proof_beside_it_is_an_alarm() {
    let f = Fakes::new();
    let r = Run { f: &f, ss: "NEQ", fuzz: "NO-COUNTEREXAMPLE" };
    std::fs::write(&f.case, pair(&EQ_OK, &["-- expect frontend: emit"])).unwrap();
    // A model refutes the plan, not the pair: the plan may lack a constraint the DDL has. So it
    // is no invariant failure on an equivalent pair, only an unpinned answer, which --bless takes.
    let ran = r.main_env(&[], FE_CVC5, &[("FAKE_CVC5", "NEQ")]);
    assert_eq!(ran.code, 1, "{}{}", ran.out, ran.err);
    assert!(ran.out.contains("+ model"), "{}", ran.out);
    assert_eq!(r.main_env(&["--bless"], FE_CVC5, &[("FAKE_CVC5", "NEQ")]).code, 0);
    assert!(read(&f.case).contains("-- expect cvc5: model\n"), "{}", read(&f.case));
    assert_eq!(r.main_env(&[], FE_CVC5, &[("FAKE_CVC5", "NEQ")]).code, 0);
    // A proof over the same plan contradicts it, whatever the pins say.
    let ran = r.main_env(&[], "frontend,cvc5,sqleq-solver", &[("FAKE_CVC5", "NEQ"), ("FAKE_SS", "EQ")]);
    assert_eq!(ran.code, 1);
    assert!(ran.out.contains("Alarms"), "{}", ran.out);
    // The same answer under uninterpreted symbols is a candidate, not a claim: `no-proof`.
    let ran = r.main_env(&["--bless"], FE_CVC5, &[("FAKE_CVC5", "NEQ"), ("FAKE_CVC5_INEXACT", "1")]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    assert!(read(&f.case).contains("-- expect cvc5: no-proof\n"), "{}", read(&f.case));
}

#[test]
fn a_cvc5_proof_on_a_non_equivalent_pair_fails_and_an_exact_model_pins() {
    let f = Fakes::new();
    let r = Run { f: &f, ss: "NEQ", fuzz: "NOT-EQUIVALENT" };
    std::fs::write(&f.case, pair(&NEQ_OK, &["-- expect frontend: emit"])).unwrap();
    let ran = r.main_env(&[], FE_CVC5, &[("FAKE_CVC5", "EQ")]);
    assert_eq!(ran.code, 1, "{}{}", ran.out, ran.err);
    assert!(ran.out.contains("‼ proved"), "{}", ran.out);
    assert_eq!(r.main_env(&["--bless"], FE_CVC5, &[("FAKE_CVC5", "NEQ")]).code, 0);
    assert!(read(&f.case).contains("-- expect cvc5: model\n"), "{}", read(&f.case));
    assert_eq!(r.main_env(&[], FE_CVC5, &[("FAKE_CVC5", "NEQ")]).code, 0);
}

#[test]
fn the_cvc5_driver_gets_the_plan_under_the_case_name() {
    let f = Fakes::new();
    std::fs::write(&f.case, pair(&EQ_OK, &[])).unwrap();
    let argv_log = f.path().join("cvc5.argv");
    let log = argv_log.to_string_lossy().into_owned();
    let out = f.path().join("out.json").to_string_lossy().into_owned();
    let argv: Vec<String> = [
        "--expect", "report-only", "--axes", FE_CVC5, "-j", "1",
        "--cvc5-semantics", "sets", "--cvc5-opt", "bags-deq-decompose=false", "--cvc5-timeout", "1500",
        "--json", &out,
        "--frontend", &f.frontend.to_string_lossy(), "--cvc5-bin", &f.cvc5.to_string_lossy(),
        &f.case.to_string_lossy(),
    ]
    .iter()
    .map(|x| s(x))
    .collect();
    let ran = run(f.path(), &argv, &[("FAKE_CVC5", "EQ"), ("FAKE_CVC5_ARGV", &log)]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    // Under set semantics a proof is about the approximation: its own word, which claims nothing.
    let v: serde_json::Value = serde_json::from_str(&read(Path::new(&out))).unwrap();
    assert_eq!(v["cases"][0]["c_bucket"], "proved-sets", "{v}");
    let argv = std::fs::read_to_string(&argv_log).unwrap();
    assert!(argv.contains("--semantics=sets"), "{argv}");
    assert!(argv.contains("--opt=bags-deq-decompose=false"), "{argv}");
    assert!(argv.contains("--timeout-ms="), "{argv}");
    let job: String = argv.split_whitespace().find(|a| a.ends_with(".job.jsonl")).unwrap().to_string();
    let line = std::fs::read_to_string(&job).unwrap_or_default();
    // Under --keep the job survives; without it the directory is gone by now, and the argument
    // alone says the driver was handed a job file.
    assert!(line.is_empty() || line.contains("\"ir\""), "{line}");
}

#[test]
fn a_cvc5_bounded_pin_is_checked_at_the_bound_its_header_names() {
    let f = Fakes::new();
    let r = Run { f: &f, ss: "NEQ", fuzz: "NOT-EQUIVALENT" };
    std::fs::write(&f.case, pair(&NEQ_OK, &["-- expect frontend: emit"])).unwrap();
    let argv_log = f.path().join("cvc5.argv");
    let log = argv_log.to_string_lossy().into_owned();
    let env = [("FAKE_CVC5", "BOUNDED"), ("FAKE_CVC5_ARGV", log.as_str())];
    let bounds = || {
        let argv = std::fs::read_to_string(&argv_log).unwrap_or_default();
        let _ = std::fs::remove_file(&argv_log);
        argv.split_whitespace().filter(|a| a.starts_with("--bound=")).map(str::to_string).collect::<Vec<_>>()
    };
    // Blessed at bound 2, the pin carries the bound beside it.
    let ran = r.main_env(&["--bless", "--cvc5-bound", "2"], "frontend,cvc5-bounded", &env);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    assert!(read(&f.case).contains("-- expect cvc5-bounded: no-model\n-- cvc5-bound: 2\n"), "{}", read(&f.case));
    assert_eq!(bounds(), ["--bound=2"]);
    // A pinned run asks at the header's bound, whatever --cvc5-bound says.
    for extra in [vec![], vec!["--cvc5-bound", "3"]] {
        let ran = r.main_env(&extra, "frontend,cvc5-bounded", &env);
        assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
        assert_eq!(bounds(), ["--bound=2"], "{extra:?}");
        // and the run says it asks at that bound, not the command line's
        assert!(ran.out.contains("asking sqleq-cvc5 (bags, at most 2 rows a table)"), "{}", ran.out);
        assert!(ran.out.contains("a pin's cvc5-bound, else at most"), "{}", ran.out);
    }
    // Outside pinned mode --cvc5-bound decides.
    let argv: Vec<String> = ["--expect", "report-only", "--axes", "frontend,cvc5-bounded", "--cvc5-bound", "3"]
        .iter()
        .map(|x| s(x))
        .chain(["--frontend", &f.frontend.to_string_lossy(), "--cvc5-bin", &f.cvc5.to_string_lossy()].iter().map(|x| s(x)))
        .chain([f.case.to_string_lossy().into_owned()])
        .collect();
    let ran = run(f.path(), &argv, &env);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    assert_eq!(bounds(), ["--bound=3"]);
}

const FE_SS: &str = "frontend,sqleq-solver";

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap()
}

#[test]
fn a_false_proof_fails_and_bless_will_not_pin_it() {
    let f = Fakes::new();
    let r = Run { f: &f, ss: "EQ", fuzz: "NO-COUNTEREXAMPLE" };
    let text = pair(&NEQ_OK, &["-- expect frontend: emit"]);
    std::fs::write(&f.case, &text).unwrap();
    let ran = r.main(&[], FE_SS);
    assert_eq!(ran.code, 1);
    assert!(ran.out.contains("‼ proved"), "{}", ran.out);
    assert_eq!(r.main(&["--bless"], FE_SS).code, 1, "a bless run that leaves an invariant fails");
    assert_eq!(read(&f.case), text, "bless must not touch an invariant");

    // A person marks it known: the run passes while the bug reproduces ...
    std::fs::write(
        &f.case,
        pair(&NEQ_OK, &["-- expect frontend: emit", "-- expect sqleq-solver: proved !known-unsound"]),
    )
    .unwrap();
    assert_eq!(r.main(&[], FE_SS).code, 0);
    // ... and fails the run that fixes it, until bless drops the marker.
    let fixed = Run { ss: "NEQ", ..r };
    let ran = fixed.main(&[], FE_SS);
    assert_eq!(ran.code, 1);
    assert!(ran.out.contains("no longer reproduces"), "{}", ran.out);
    assert_eq!(fixed.main(&["--bless"], FE_SS).code, 0);
    assert!(read(&f.case).contains("-- expect sqleq-solver: no-proof\n"));
    assert!(!read(&f.case).contains("!known-unsound"));
}

#[test]
fn the_old_axis_name_is_read_and_a_rewritten_pin_gets_the_new_one() {
    let f = Fakes::new();
    let r = Run { f: &f, ss: "NEQ", fuzz: "NO-COUNTEREXAMPLE" };
    // `sqlsolver-rust` was sqleq-solver's axis before the rename: a pin under it still holds ...
    std::fs::write(&f.case, pair(&NEQ_OK, &["-- expect frontend: emit", "-- expect sqlsolver-rust: no-proof"]))
        .unwrap();
    assert_eq!(r.main(&[], "frontend,sqlsolver-rust").code, 0);
    assert_eq!(r.main(&[], FE_SS).code, 0);
    // ... and once it moves, `--bless` writes it back under the new name.
    let r = Run { ss: "UNKNOWN", ..r };
    std::fs::write(&f.case, pair(&NEQ_OK, &["-- expect frontend: emit", "-- expect sqlsolver-rust: unsupported"]))
        .unwrap();
    assert_eq!(r.main(&[], FE_SS).code, 1);
    assert_eq!(r.main(&["--bless"], FE_SS).code, 0);
    assert!(read(&f.case).contains("-- expect sqleq-solver: no-proof\n"));
    assert!(!read(&f.case).contains("sqlsolver-rust"));
}

#[test]
fn a_false_refutation_fails() {
    let f = Fakes::new();
    let r = Run { f: &f, ss: "NEQ", fuzz: "NOT-EQUIVALENT" };
    std::fs::write(&f.case, pair(&EQ_OK, &[])).unwrap();
    assert_eq!(r.main(&["--bless"], "fuzz").code, 1);
    assert!(!read(&f.case).contains("-- expect fuzz:"));
}

/// #474. A pair in which a query ends in an `ORDER BY` the frontend does not show the same on
/// both sides: every claim is of the rows and says so, in the pins too. Such a pin is evidence
/// for `truth: equivalent-unordered` and for no other; a plain proof contradicts that truth, as
/// any proof contradicts `not-equivalent`.
#[test]
fn a_proof_of_the_rows_alone_is_pinned_as_one_and_is_evidence_for_its_own_truth() {
    let f = Fakes::new();
    let r = Run { f: &f, ss: "EQ", fuzz: "NO-COUNTEREXAMPLE-UNORDERED" };
    let all = "frontend,fuzz,sqleq-solver,cvc5";
    let env = [("FAKE_FE_ORDER", DIFFERS), ("FAKE_FUZZ_ORDER", "differs"), ("FAKE_CVC5", "EQ")];
    std::fs::write(&f.case, pair(&EQU_OK, &[])).unwrap();
    assert_eq!(r.main_env(&[], all, &env).code, 1, "unpinned");
    let ran = r.main_env(&["--bless"], all, &env);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let blessed = read(&f.case);
    for line in [
        "-- expect frontend: emit\n",
        "-- expect fuzz: no-counterexample-unordered\n",
        "-- expect sqleq-solver: proved-unordered\n",
        "-- expect cvc5: proved-unordered\n",
    ] {
        assert!(blessed.contains(line), "{line} in {blessed}");
    }
    let ran = r.main_env(&[], all, &env);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    assert!(ran.out.contains("EQ-U"), "the table names the truth\n{}", ran.out);

    // The same answers with no finding beside them are plain proofs: of an order the pair has not.
    let plain = Run { fuzz: "NO-COUNTEREXAMPLE", ..r };
    let ran = plain.main_env(&[], "frontend,sqleq-solver", &[]);
    assert_eq!(ran.code, 1, "{}{}", ran.out, ran.err);
    assert!(ran.out.contains("‼ proved"), "{}", ran.out);
    assert_eq!(plain.main_env(&["--bless"], "frontend,sqleq-solver", &[]).code, 1);
    assert_eq!(read(&f.case), blessed, "bless must not touch an invariant");

    // A counterexample in the rows contradicts it too.
    let refuted = Run { ss: "NEQ", fuzz: "NOT-EQUIVALENT", ..r };
    let ran = refuted.main_env(&[], "fuzz", &[]);
    assert_eq!(ran.code, 1, "{}{}", ran.out, ran.err);
    assert!(ran.out.contains("‼ counterexample"), "{}", ran.out);

    // On a non-equivalent pair a proof of the rows is as false as any.
    std::fs::write(&f.case, pair(&NEQ_OK, &["-- expect frontend: emit"])).unwrap();
    let ran = r.main_env(&[], "frontend,sqleq-solver", &env);
    assert_eq!(ran.code, 1, "{}{}", ran.out, ran.err);
    assert!(ran.out.contains("‼ proved-unordered"), "{}", ran.out);

    // On an equivalent pair it claims less than is true: it pins, and is no evidence, so the
    // pair keeps its `argument:`.
    std::fs::write(&f.case, pair(&EQ_OK, &[])).unwrap();
    assert_eq!(r.main_env(&["--bless"], "frontend,sqleq-solver", &env).code, 0);
    assert!(read(&f.case).contains("-- expect sqleq-solver: proved-unordered\n"), "{}", read(&f.case));
    assert_eq!(r.main_env(&[], "frontend,sqleq-solver", &env).code, 0);
    let bare = read(&f.case).replace("-- argument: because\n", "");
    std::fs::write(&f.case, bare).unwrap();
    let ran = r.main_env(&[], "frontend,sqleq-solver", &env);
    assert_eq!(ran.code, 1, "a proof of the rows is no evidence that the lists are one\n{}{}", ran.out, ran.err);
}

/// #474, the default policy: a proof of the rows alone does not pass `--expect equivalent`, where
/// it passed before, and `--order ignore` is the comparison of before.
#[test]
fn a_proof_of_the_rows_alone_fails_the_default_policy_unless_the_order_is_ignored() {
    let f = Fakes::new();
    std::fs::write(&f.case, pair(&EQ_OK, &[])).unwrap();
    let out = f.path().join("out.json");
    let go = |extra: &[&str], order: &str| {
        let _ = std::fs::remove_file(&out);
        let _ = std::fs::remove_file(&f.argv_log);
        let mut argv: Vec<String> = ["--axes", "frontend,sqleq-solver", "-j", "1"].iter().map(|x| s(x)).collect();
        for (flag, bin) in [("--frontend", &f.frontend), ("--sqleq-solver-bin", &f.solver), ("--json", &out)] {
            argv.extend([s(flag), bin.to_string_lossy().into_owned()]);
        }
        argv.extend(extra.iter().map(|x| s(x)));
        argv.push(f.case.to_string_lossy().into_owned());
        let log = f.argv_log.to_string_lossy().into_owned();
        let ran = run(f.path(), &argv, &[("FAKE_ARGV", &log), ("FAKE_SS", "EQ"), ("FAKE_FE_ORDER", order)]);
        let report: serde_json::Value =
            std::fs::read_to_string(&out).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        (ran, report["cases"][0].clone())
    };
    // Two orderings that differ: proved, of the rows, and no pass.
    let (ran, c) = go(&[], DIFFERS);
    assert_eq!(ran.code, 1, "{}{}", ran.out, ran.err);
    assert_eq!(c["s_bucket"], "proved-unordered", "{c}");
    assert_eq!(c["order"], serde_json::json!({"finding": "unordered", "reason": "differs"}), "{c}");
    assert!(ran.out.contains("proved-unordered"), "{}", ran.out);
    assert!(ran.out.contains("--order ignore"), "the report says what the word means\n{}", ran.out);
    assert!(!read(&f.argv_log).contains("--order"), "the frontend compares the order unasked");
    // The same run, ignoring the order: the answer and the exit code of before. The frontend is
    // told too, so that it puts no sort key into the plan for the provers.
    let (ran, c) = go(&["--order", "ignore"], DIFFERS);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    assert_eq!(c["s_bucket"], "proved", "{c}");
    assert!(c.get("order").is_none(), "{c}");
    assert!(!ran.out.contains("unordered"), "{}", ran.out);
    let asked = read(&f.argv_log);
    assert!(asked.lines().next().is_some_and(|lowering| lowering.starts_with("--order ignore ")), "{asked}");
    // Ordered alike, and with no ORDER BY at all: a pass, as before.
    let (ran, c) = go(&[], r#"{"finding": "same"}"#);
    assert_eq!((ran.code, c["s_bucket"].as_str()), (0, Some("proved")), "{}{}", ran.out, ran.err);
    let (ran, c) = go(&[], "");
    assert_eq!((ran.code, c["s_bucket"].as_str()), (0, Some("proved")), "{}{}", ran.out, ran.err);
    assert!(c.get("order").is_none(), "{c}");
    // A finding this build does not know is never the same order.
    let (ran, c) = go(&[], r#"{"finding": "sorted"}"#);
    assert_eq!((ran.code, c["s_bucket"].as_str()), (1, Some("proved-unordered")), "{}{}", ran.out, ran.err);
}

#[test]
fn bless_round_trip() {
    let f = Fakes::new();
    let r = Run { f: &f, ss: "NEQ", fuzz: "NO-COUNTEREXAMPLE" };
    let all = "frontend,fuzz,sqleq-solver";
    std::fs::write(&f.case, pair(&NEQ_OK, &[])).unwrap();
    assert_eq!(r.main(&[], all).code, 1, "unpinned");
    assert_eq!(r.main(&["--bless"], all).code, 0);
    let blessed = read(&f.case);
    for line in ["-- expect frontend: emit\n", "-- expect fuzz: no-counterexample\n", "-- expect sqleq-solver: no-proof\n"] {
        assert!(blessed.contains(line), "{line} in {blessed}");
    }
    assert_eq!(r.main(&[], all).code, 0);
    let ran = r.main(&["--bless"], all);
    assert_eq!(ran.code, 0);
    assert_eq!(read(&f.case), blessed);
    assert!(ran.out.contains("blessed 0 file(s)"), "{}", ran.out);
}

/// #346. One run that pins an axis that had no line and re-pins a later axis whose answer moved:
/// the new line goes in above the stale one, which is then rewritten where it now stands. It was
/// rewritten where it had stood, over the new line, and the header was left with two lines for
/// the later axis, which every later run refused.
#[test]
fn bless_pins_a_missing_axis_and_repins_a_later_one_in_one_run() {
    let f = Fakes::new();
    let r = Run { f: &f, ss: "NEQ", fuzz: "NO-COUNTEREXAMPLE" };
    std::fs::write(&f.case, pair(&NEQ_OK, &["-- expect sqleq-solver: unsupported"])).unwrap();
    let ran = r.main(&["--bless"], FE_SS);
    assert_eq!(ran.code, 0, "{}", ran.out);
    let blessed = read(&f.case);
    assert!(blessed.contains("-- expect frontend: emit\n-- expect sqleq-solver: no-proof\n"), "{blessed}");
    assert!(!blessed.contains("unsupported"), "{blessed}");
    assert_eq!(r.main(&[], FE_SS).code, 0);
}

#[test]
fn an_improvement_fails_until_blessed() {
    let f = Fakes::new();
    let r = Run { f: &f, ss: "EQ", fuzz: "NO-COUNTEREXAMPLE" };
    std::fs::write(&f.case, pair(&EQ_OK, &["-- expect frontend: emit", "-- expect sqleq-solver: no-proof"])).unwrap();
    let ran = r.main(&[], FE_SS);
    assert_eq!(ran.code, 1);
    assert!(ran.out.contains("no-proof→proved"), "{}", ran.out);
}

#[test]
fn a_lint_error_fails_and_bless_skips_the_file() {
    let f = Fakes::new();
    let r = Run { f: &f, ss: "NEQ", fuzz: "NO-COUNTEREXAMPLE" };
    let text = pair(&["-- truth: not-equivalent", "-- origin: x"], &[]);
    std::fs::write(&f.case, &text).unwrap();
    assert_eq!(r.main(&["--bless"], FE_SS).code, 1);
    assert_eq!(read(&f.case), text);
}

/// Each case runs in its own working directory, so a relative `--frontend` used to name nothing
/// there. CI passes `target/debug/...`, which is how this was found.
#[test]
fn relative_binary_paths_work() {
    let f = Fakes::new();
    let r = Run { f: &f, ss: "NEQ", fuzz: "NO-COUNTEREXAMPLE" };
    std::fs::write(
        &f.case,
        pair(
            &NEQ_OK,
            &["-- expect frontend: emit", "-- expect fuzz: no-counterexample", "-- expect sqleq-solver: no-proof"],
        ),
    )
    .unwrap();
    let argv: Vec<String> = [
        "--expect",
        "pinned",
        "--axes",
        "frontend,fuzz,sqleq-solver",
        "-j",
        "1",
        "--frontend",
        "fe",
        "--sqleq-solver-bin",
        "ss",
        "--fuzz-bin",
        "fz",
        "case.sql",
    ]
    .iter()
    .map(|x| s(x))
    .collect();
    let ran = r.raw(f.path(), &argv);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
}

#[test]
fn the_catalog_header_reaches_the_frontend() {
    let f = Fakes::new();
    let r = Run { f: &f, ss: "NEQ", fuzz: "NO-COUNTEREXAMPLE" };
    std::fs::write(&f.case, pair(&NEQ_OK, &["-- catalog: inferred-seeded"])).unwrap();
    r.main(&[], FE_SS);
    let first = read(&f.argv_log).lines().next().unwrap_or("").to_string();
    assert!(first.split(' ').any(|a| a == "--infer-seeded"), "{first}");
}

/// `--catalog` is the catalog of a pair whose header names none, and a header wins over it. The
/// frontend reads the header too and refuses a flag for another catalog than it names (#519), so
/// the flag it is handed is the header's own, and none where the header says `declared`.
#[test]
fn the_catalog_flag_is_the_default_and_a_header_wins() {
    let f = Fakes::new();
    let log = f.argv_log.to_string_lossy().into_owned();
    let env = [("FAKE_ARGV", log.as_str())];
    let rows: [(&[&str], &str, &[&str]); 6] = [
        (&[], "declared", &[]),
        (&[], "inferred", &["--infer"]),
        (&[], "inferred-seeded", &["--infer-seeded"]),
        (&["-- catalog: inferred"], "inferred-seeded", &["--infer"]),
        (&["-- catalog: inferred-seeded"], "inferred", &["--infer-seeded"]),
        (&["-- catalog: declared"], "inferred", &[]),
    ];
    for (header, flag, handed) in rows {
        let _ = std::fs::remove_file(&f.argv_log);
        std::fs::write(&f.case, pair(&NEQ_OK, header)).unwrap();
        let (ran, _) = reported(&f, "frontend", &["--catalog", flag], &env);
        assert_eq!(ran.code, 0, "{header:?} --catalog {flag}: {}{}", ran.out, ran.err);
        let first = read(&f.argv_log).lines().next().unwrap_or("").to_string();
        let got: Vec<&str> = first.split(' ').filter(|a| a.starts_with("--infer")).collect();
        assert_eq!(got, handed, "{header:?} --catalog {flag}: {first}");
    }
}

#[test]
fn fuzz_alone_needs_no_frontend() {
    let f = Fakes::new();
    let r = Run { f: &f, ss: "NEQ", fuzz: "NO-COUNTEREXAMPLE" };
    std::fs::write(&f.case, pair(&NEQ_OK, &["-- expect fuzz: no-counterexample"])).unwrap();
    assert_eq!(r.main(&[], "fuzz").code, 0);
    assert!(!f.argv_log.exists());
}

/// A missing tool or a bad flag is exit 2, never 1: it is not a case that failed.
#[test]
fn setup_errors_exit_2() {
    let f = Fakes::new();
    let r = Run { f: &f, ss: "NEQ", fuzz: "NO-COUNTEREXAMPLE" };
    std::fs::write(&f.case, pair(&NEQ_OK, &[])).unwrap();
    let plan = f.path().join("plan.json");
    std::fs::write(&plan, "{}").unwrap();
    let nope = f.path().join("nope").to_string_lossy().into_owned();
    let fz = f.fuzz.to_string_lossy().into_owned();
    let rows: Vec<(Vec<&str>, &Path)> = vec![
        (vec!["--expect", "pinned", "--axes", "fuzz", "--fuzz-bin", &nope], &f.case),
        (vec!["--expect", "pinned", "--axes", "frontend,qd"], &f.case),
        // The JVM fork of the original SQLSolver is gone, its axis and its switch.
        (vec!["--expect", "pinned", "--axes", "sqleq-solver,sqlsolver-jvm"], &f.case),
        (vec!["--sqlsolver-jvm"], &f.case),
        (vec!["--expect", "equivalent", "--axes", "frontend"], &f.case),
        (vec!["--expect", "report-only", "--bless"], &f.case),
        (vec!["--expect", "pinned", "--axes", "frontend"], &plan),
        // The pins are bags answers; a set-semantics answer could only ever be blessed wrongly.
        (vec!["--expect", "pinned", "--bless", "--axes", "frontend,cvc5", "--cvc5-semantics", "sets"], &f.case),
        (vec!["--expect", "pinned", "--axes", "frontend,cvc5", "--cvc5-semantics", "sets"], &f.case),
        // The pins are answers at seed 0; another seed's could only ever be blessed wrongly.
        (vec!["--expect", "pinned", "--bless", "--axes", "fuzz", "--fuzz-bin", &fz, "--fuzz-seed", "1"], &f.case),
        (vec!["--expect", "pinned", "--axes", "fuzz", "--fuzz-bin", &fz, "--fuzz-seed", "1"], &f.case),
        (vec!["--expect", "report-only", "--axes", "fuzz", "--fuzz-bin", &fz, "--fuzz-seed", "minus one"], &f.case),
        // A pin is an answer about the pair as two lists; one made without its order would be
        // another pin.
        (vec!["--expect", "pinned", "--axes", "frontend", "--order", "ignore"], &f.case),
        (vec!["--expect", "report-only", "--axes", "frontend", "--order", "sorted"], &f.case),
        (vec!["--jobs", "many"], &f.case),
    ];
    for (argv, path) in rows {
        let mut a: Vec<String> = argv.iter().map(|x| s(x)).collect();
        a.extend([s("--frontend"), f.frontend.to_string_lossy().into_owned(), path.to_string_lossy().into_owned()]);
        let ran = r.raw(f.path(), &a);
        assert_eq!(ran.code, 2, "{argv:?}: {}{}", ran.out, ran.err);
    }
    // The seed is refused for what it is, and only beside the pins: the same run reports at seed 1.
    let seeded = |expect: &str| {
        let a: Vec<String> = ["--expect", expect, "--axes", "fuzz", "--fuzz-bin", &fz, "--fuzz-seed", "1"]
            .iter()
            .map(|x| s(x))
            .chain([f.case.to_string_lossy().into_owned()])
            .collect();
        r.raw(f.path(), &a)
    };
    let pinned = seeded("pinned");
    assert!(pinned.err.contains("the seed its pins were blessed at"), "{}", pinned.err);
    let report = seeded("report-only");
    assert_eq!(report.code, 0, "{}{}", report.out, report.err);
    assert!(report.out.contains("trials at seed 1"), "{}", report.out);
}

#[test]
fn fuzz_labels_map_to_their_kind() {
    let f = Fakes::new();
    let case = f.path().join("c.sql");
    std::fs::write(&case, "").unwrap();
    let rows = [
        ("echo NOT-EQUIVALENT; echo 'counterexample: t=[(0)]'", ("counterexample", "t=[(0)]")),
        ("echo NO-COUNTEREXAMPLE", ("no-counterexample", "")),
        // No rows that differ, and their order not compared (#474): a word of its own.
        ("echo NO-COUNTEREXAMPLE-UNORDERED; echo 'order: unordered (one-side)'", ("no-counterexample-unordered", "")),
        ("echo NOT-EQUIVALENT-GATHER; echo 'counterexample: $1=0'", ("counterexample-gather", "$1=0")),
        ("echo NO-COUNTEREXAMPLE-GATHER", ("no-counterexample-gather", "")),
        // A caveat is the note of a verdict with nothing else to show (#381), never of one with a
        // counterexample.
        ("echo NO-COUNTEREXAMPLE; echo 'caveat: no generated row of t was accepted'", ("no-counterexample", "caveat: no generated row of t was accepted")),
        ("echo NOT-EQUIVALENT; echo 'counterexample: t=[(0)]'; echo 'caveat: 1 undeclared types read as text'", ("counterexample", "t=[(0)]")),
        ("echo 'NOT-COMPARABLE:gather: generated cells'", ("not-comparable", "gather: generated cells")),
        ("echo 'PARAM-MISALIGNED:$1 vs $2'", ("param-misaligned", "$1 vs $2")),
        ("echo 'ERROR:Binder Error'", ("error", "Binder Error")),
        ("echo 'ERROR:no such column'; echo 'engine: postgres 17.11'; echo 'engine refused: no such column'", ("error", "no such column")),
        ("echo boom >&2; exit 1", ("error", "boom")),
        // No refusal: the same words in a line that is not the last, that says more, that repeats
        // the note and not the error, or that is of another verdict.
        ("echo 'ERROR:boom'; echo 'caveat: no generated row of t'; echo 'engine refused: boom'; echo 'x was accepted'", ("error", "boom")),
        ("echo 'ERROR:boom'; echo 'caveat: no generated row of t'; echo 'engine refused: boom was accepted'", ("error", "boom")),
        ("echo 'ERROR:boom'; echo 'counterexample: x was accepted'; echo 'engine refused: x was accepted'", ("error", "x was accepted")),
        ("echo NOT-EQUIVALENT; echo 'counterexample: a'; echo 'engine refused: a'", ("counterexample", "a")),
        // A refusal, whatever the lines before it say.
        ("echo 'ERROR:no such column'; echo 'counterexample: x'; echo 'engine refused: x'; echo 'engine refused: no such column'", ("error", "x")),
    ];
    for (i, (body, (word, note))) in rows.iter().enumerate() {
        let fake = exe(&f.path().join(format!("fz{i}")), &format!("{body}\n"));
        let path = case.to_string_lossy();
        let a = spawning(|| {
            sqleq::check::axes::fuzz::fuzz_one(&fake.to_string_lossy(), Pair::File(&path), 10.0, 0, sqleq::Dialect::Postgres, true)
        });
        assert_eq!((a.word.as_str(), a.note.as_str()), (*word, *note), "{body}");
        // The default seed is not written out, so a default run's record is the one it always was.
        assert!(a.raw.iter().all(|r| r.get("seed").is_none()), "{body}: {:?}", a.raw);
        // The engine's refusal is in the record where sqleq-fuzz prints one, and nowhere else (#472).
        let refusal = a.raw.as_ref().and_then(|r| r.get("engine_refused")).and_then(|v| v.as_str());
        assert_eq!(refusal, body.contains("ERROR:no such column").then_some("no such column"), "{body}");
    }
}

/// `--lean` attaches sqleq-lean's verdicts to the right cases, by path.
#[test]
fn lean_verdicts_attach_by_path_and_json_cases_are_skipped() {
    let f = Fakes::new();
    // A stand-in: answers `proved-gather` for a path ending in a.sql, and says nothing at all about
    // any other, which the harness must report as `missing`.
    let fake = exe(
        &f.path().join("sqleq-lean"),
        r#"out=""; prev=""; body=""
for a in "$@"; do
    [ "$prev" = "--json" ] && out=$a
    case "$a" in *a.sql) body="$body\"$a\": {\"verdict\": \"proved-gather\", \"shape\": \"row-major\", \"ms\": 3}" ;; esac
    prev=$a
done
printf '{%s}' "$body" > "$out"
"#,
    );
    let at = |rel: &str| f.path().join(rel).to_string_lossy().into_owned();
    let mut cases = vec![Case::new("dir1/a.sql", &at("dir1/a.sql")), Case::new("dir2/b.sql", &at("dir2/b.sql")), Case::new("p.json", &at("p.json"))];
    let stats = spawning(|| sqleq::check::axes::lean::run_lean(&mut cases, &fake.to_string_lossy(), 2, 10.0, None, None));
    assert_eq!(stats.rows, 2);
    let a = &cases[0];
    assert_eq!(
        (a.l_verdict.as_deref(), a.l_shape.as_str(), a.l_ms.clone()),
        (Some("proved-gather"), "row-major", Some(serde_json::json!(3)))
    );
    assert_eq!(cases[1].l_verdict.as_deref(), Some("missing"));
    assert_eq!(cases[2].l_verdict, None, "a pre-parsed .json plan has no pair file to read");
}

/// Issue #93: a pair the frontend refuses is `x` against `x` or not by its text, cut into statements
/// where Postgres cuts it. Cut at the `;` inside each dollar-quoted literal, two different queries
/// left equal halves once the halves that start with `set ` were dropped as declarations.
#[test]
fn a_refused_pairs_text_is_cut_where_postgres_ends_its_statements() {
    let f = Fakes::new();
    let side = |v: &str| format!("SELECT \"id\", row_number() OVER () FROM \"t\" WHERE \"s\" = $${v}$$;");
    for (b, trivial) in [("x; set z", false), ("x; set y", true)] {
        let sql = format!(
            "{LICENCE}\n-- truth: not-equivalent\n-- origin: a test\n-- witness: t = {{(1, 'x; set y')}}\n\n\
             create table \"t\" (\"id\" INTEGER PRIMARY KEY, \"s\" TEXT);\n{}\n{}\n",
            side("x; set y"),
            side(b)
        );
        std::fs::write(&f.case, sql).unwrap();
        let out = f.path().join("out.json");
        let argv: Vec<String> = [
            "--expect",
            "report-only",
            "--axes",
            "frontend",
            "-j",
            "1",
            "--frontend",
            &f.frontend.to_string_lossy(),
            "--json",
            &out.to_string_lossy(),
            &f.case.to_string_lossy(),
        ]
        .iter()
        .map(|x| s(x))
        .collect();
        let log = f.argv_log.to_string_lossy().into_owned();
        let ran = run(f.path(), &argv, &[("FAKE_ARGV", &log), ("FAKE_FE_STATUS", "unsupported")]);
        assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
        let v: serde_json::Value = serde_json::from_str(&read(&out)).unwrap();
        let c = &v["cases"][0];
        assert_eq!((c["trivial"].as_bool(), c["trivial_basis"].as_str()), (Some(trivial), Some("text")), "{b}: {c}");
    }
}

const MYSQL: &str = "-- dialect: mysql";

/// One report-only run over the stand-ins, `-j 1`, and its report.
fn reported(f: &Fakes, axes: &str, extra: &[&str], env: &[(&str, &str)]) -> (Ran, serde_json::Value) {
    let out = f.path().join("report.json");
    let _ = std::fs::remove_file(&out);
    let mut argv: Vec<String> = ["--expect", "report-only", "--axes", axes, "-j", "1"].iter().map(|x| s(x)).collect();
    for (flag, bin) in [
        ("--frontend", &f.frontend),
        ("--sqleq-solver-bin", &f.solver),
        ("--fuzz-bin", &f.fuzz),
        ("--cvc5-bin", &f.cvc5),
        ("--lean-bin", &f.lean),
        ("--json", &out),
    ] {
        argv.extend([s(flag), bin.to_string_lossy().into_owned()]);
    }
    argv.extend(extra.iter().map(|x| s(x)));
    argv.push(f.case.to_string_lossy().into_owned());
    let ran = run(f.path(), &argv, env);
    let report: serde_json::Value =
        std::fs::read_to_string(&out).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    (ran, report)
}

/// A pair's dialect is its header's. It goes to the frontend by name and picks the engine
/// sqleq-fuzz runs the pair on, whatever the environment says; a pair with no header is
/// PostgreSQL's, lowered and fuzzed by the commands it always was.
#[test]
fn the_dialect_header_reaches_the_frontend_and_picks_the_fuzz_engine() {
    let f = Fakes::new();
    let fuzz_argv = f.path().join("fuzz.argv");
    let (log, fz) = (f.argv_log.to_string_lossy().into_owned(), fuzz_argv.to_string_lossy().into_owned());
    let env = [
        ("FAKE_ARGV", log.as_str()),
        ("FAKE_FUZZ", "NO-COUNTEREXAMPLE"),
        ("FAKE_FUZZ_ARGV", fz.as_str()),
        ("SQLEQ_FUZZ_ENGINE", "duckdb"),
    ];
    let rows: [(&[&str], Option<&str>, &str); 3] =
        [(&[MYSQL], Some("mysql"), "mysql"), (&[], None, "postgres"), (&["-- dialect: postgres"], None, "postgres")];
    for (header, dialect, engine) in rows {
        let _ = std::fs::remove_file(&f.argv_log);
        let _ = std::fs::remove_file(&fuzz_argv);
        std::fs::write(&f.case, pair(&NEQ_OK, header)).unwrap();
        let (ran, report) = reported(&f, "frontend,fuzz", &[], &env);
        assert_eq!(ran.code, 0, "{header:?}: {}{}", ran.out, ran.err);
        let frontend = read(&f.argv_log);
        assert_eq!(frontend.contains("--dialect mysql"), dialect.is_some(), "{header:?}: {frontend}");
        assert!(!frontend.contains("--dialect postgres"), "PostgreSQL is lowered by the command it always was: {frontend}");
        let fuzz = read(&fuzz_argv);
        assert!(fuzz.contains(&format!("--engine {engine}")), "{header:?}: {fuzz}");
        let case = &report["cases"][0];
        assert_eq!(case["dialect"].as_str(), dialect, "{header:?}: {case}");
        assert_eq!(case["f_verdict"], "no-counterexample", "{case}");
        // And so does the report's fuzz section.
        let database = if engine == "mysql" { "MySQL" } else { "PostgreSQL" };
        let section: Vec<&str> = ran.out.lines().filter(|l| l.starts_with("  Fuzz axis")).collect();
        assert_eq!(section, [format!("  Fuzz axis  — sqleq-fuzz, random instances in {database}")], "{}", ran.out);
        // The run's record of how sqleq-fuzz was asked names the engine too.
        let args: Vec<&str> =
            report["meta"]["fuzz"]["args"].as_array().unwrap().iter().filter_map(|a| a.as_str()).collect();
        assert!(args.ends_with(&["--engine", engine]), "{header:?}: {args:?}");
    }
}

/// A fuzz verdict is about the database that ran the pair, and sqleq-fuzz says which that was. One
/// that names another engine than the pair's dialect asks for is no verdict on the pair: a
/// sqleq-fuzz from before the MySQL engine took its name for DuckDB's. Nor is one that names no
/// engine at all, of a pair written in MySQL.
#[test]
fn a_fuzz_verdict_counts_only_from_the_engine_of_the_pairs_dialect() {
    let f = Fakes::new();
    let verdict = |header: &[&str], engine: Option<&str>| {
        std::fs::write(&f.case, pair(&NEQ_OK, header)).unwrap();
        let mut env = vec![("FAKE_FUZZ", "NOT-EQUIVALENT")];
        env.extend(engine.map(|e| ("FAKE_FUZZ_ENGINE", e)));
        let (ran, report) = reported(&f, "fuzz", &[], &env);
        assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
        let case = &report["cases"][0];
        (case["f_verdict"].as_str().unwrap_or("").to_string(), case["f_note"].as_str().unwrap_or("").to_string())
    };
    assert_eq!(verdict(&[MYSQL], None).0, "counterexample");
    assert_eq!(verdict(&[MYSQL], Some("mysql 8.4.13")).0, "counterexample");
    let (word, note) = verdict(&[MYSQL], Some("duckdb 2.0.1"));
    assert_eq!(word, "error");
    assert!(note.contains("ran the pair on duckdb 2.0.1") && note.contains("written in mysql"), "{note}");
    assert_eq!(verdict(&[MYSQL], Some("postgres 17.11")).0, "error");
    let (word, note) = verdict(&[MYSQL], Some("none"));
    assert_eq!(word, "error");
    assert!(note.contains("does not say which engine"), "{note}");
    // A PostgreSQL pair: the engine it asked for, or none named, as before the line existed.
    assert_eq!(verdict(&[], None).0, "counterexample");
    assert_eq!(verdict(&[], Some("none")).0, "counterexample");
    assert_eq!(verdict(&[], Some("mysql 8.4.13")).0, "error");
    assert_eq!(verdict(&[], Some("duckdb 2.0.1")).0, "error");
    // Nor does another engine's refusal of a query count (#472).
    let refusal = |engine: &str| {
        std::fs::write(&f.case, pair(&NEQ_OK, &[MYSQL])).unwrap();
        // The fake's own `engine:` line would come after the refusal, which has to be the last line.
        let said = format!("ERROR:no such column\nengine: {engine}\nengine refused: no such column");
        let env = [("FAKE_FUZZ", said.as_str()), ("FAKE_FUZZ_ENGINE", "none")];
        let (_, report) = reported(&f, "fuzz", &[], &env);
        assert_eq!(report["cases"][0]["f_verdict"], "error", "{engine}");
        report["cases"][0]["f_raw"]["engine_refused"].clone()
    };
    assert_eq!(refusal("mysql 8.4.13"), "no such column");
    assert_eq!(refusal("postgres 17.11"), serde_json::Value::Null);
}

/// `--dialect` is the dialect of a pair whose header names none, and a header wins over it.
#[test]
fn the_dialect_flag_is_the_default_and_a_header_wins() {
    let f = Fakes::new();
    let log = f.argv_log.to_string_lossy().into_owned();
    let env = [("FAKE_ARGV", log.as_str())];
    let rows: [(&[&str], &str, bool); 4] = [
        (&[], "mysql", true),
        (&[], "postgres", false),
        (&["-- dialect: postgres"], "mysql", false),
        (&[MYSQL], "postgres", true),
    ];
    for (header, flag, mysql) in rows {
        let _ = std::fs::remove_file(&f.argv_log);
        std::fs::write(&f.case, pair(&NEQ_OK, header)).unwrap();
        let (ran, report) = reported(&f, "frontend", &["--dialect", flag], &env);
        assert_eq!(ran.code, 0, "{header:?} --dialect {flag}: {}{}", ran.out, ran.err);
        assert_eq!(read(&f.argv_log).contains("--dialect mysql"), mysql, "{header:?} --dialect {flag}");
        assert_eq!(report["cases"][0]["dialect"].as_str(), mysql.then_some("mysql"), "{header:?} --dialect {flag}");
    }
}

/// A prover's proof counts for a pair written in MySQL only when its row says the plan was read as
/// MySQL's. A row that names no dialect is a build older than the field, or a prover that was handed
/// another plan: an error, not a proof. What is not a claim is left as it is.
#[test]
fn a_proof_counts_only_when_the_prover_names_the_dialect_of_the_pair() {
    let f = Fakes::new();
    let log = f.argv_log.to_string_lossy().into_owned();
    std::fs::write(&f.case, pair(&EQ_OK, &[MYSQL])).unwrap();
    let ss = |verdict: &'static str, dialect: Option<&'static str>| {
        let mut env = vec![("FAKE_ARGV", log.as_str()), ("FAKE_SS", verdict)];
        env.extend(dialect.map(|d| ("FAKE_SS_DIALECT", d)));
        let (ran, report) = reported(&f, FE_SS, &[], &env);
        assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
        let case = &report["cases"][0];
        (case["s_bucket"].as_str().unwrap_or("").to_string(), case["s_note"].as_str().unwrap_or("").to_string())
    };
    assert_eq!(ss("EQ", Some("mysql")).0, "proved");
    let (bucket, note) = ss("EQ", None);
    assert_eq!(bucket, "error");
    assert!(note.contains("as postgres reads it") && note.contains("written in mysql"), "{note}");
    assert_eq!(ss("EQ", Some("postgres")).0, "error");
    assert_eq!(ss("NEQ", None).0, "no-proof");
    // And the other way round: a PostgreSQL pair answered as MySQL's.
    std::fs::write(&f.case, pair(&EQ_OK, &[])).unwrap();
    assert_eq!(ss("EQ", None).0, "proved");
    assert_eq!(ss("EQ", Some("mysql")).0, "error");
}

/// The plan of a pair file has to name the dialect the case is in: a frontend that takes
/// `--dialect mysql` and lowers the pair as PostgreSQL all the same has lowered another pair than
/// the one the fuzz runs, and nothing is asked about its plan.
#[test]
fn a_plan_of_another_dialect_than_its_pair_is_not_handed_on() {
    let f = Fakes::new();
    let log = f.argv_log.to_string_lossy().into_owned();
    std::fs::write(&f.case, pair(&EQ_OK, &[MYSQL])).unwrap();
    let env =
        [("FAKE_ARGV", log.as_str()), ("FAKE_SS", "EQ"), ("FAKE_SS_DIALECT", "mysql"), ("FAKE_FE_NO_DIALECT", "1")];
    let (ran, report) = reported(&f, FE_SS, &["--no-retry"], &env);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let case = &report["cases"][0];
    assert_eq!((case["status"].as_str(), case["lowered"].as_bool()), (Some("error"), Some(false)), "{case}");
    assert!(case["message"].as_str().unwrap_or("").contains("lowered the pair as postgres"), "{case}");
    assert_ne!(case["s_bucket"], "proved", "{case}");
}

/// A `.json` plan names its own dialect, and is read as it says: the case is in that dialect, and a
/// plan of a dialect this build does not know is not handed to a prover at all.
#[test]
fn a_plan_handed_in_is_read_in_the_dialect_it_names() {
    let f = Fakes::new();
    let log = f.argv_log.to_string_lossy().into_owned();
    let plan = f.path().join("plan.json");
    let run_plan = |text: &str, env: &[(&str, &str)]| {
        std::fs::write(&plan, text).unwrap();
        let out = f.path().join("plan-report.json");
        let argv: Vec<String> = [
            "--expect",
            "report-only",
            "--axes",
            FE_SS,
            "-j",
            "1",
            "--no-retry",
            "--frontend",
            &f.frontend.to_string_lossy(),
            "--sqleq-solver-bin",
            &f.solver.to_string_lossy(),
            "--json",
            &out.to_string_lossy(),
            &plan.to_string_lossy(),
        ]
        .iter()
        .map(|x| s(x))
        .collect();
        let mut all = vec![("FAKE_ARGV", log.as_str()), ("FAKE_SS", "EQ")];
        all.extend_from_slice(env);
        let ran = run(f.path(), &argv, &all);
        assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
        let v: serde_json::Value = serde_json::from_str(&read(&out)).unwrap();
        v["cases"][0].clone()
    };
    let mysql = r#"{"schemas": [], "queries": [{"scan": 0}, {"scan": 1}], "dialect": "mysql"}"#;
    let case = run_plan(mysql, &[("FAKE_SS_DIALECT", "mysql")]);
    assert_eq!((case["dialect"].as_str(), case["s_bucket"].as_str()), (Some("mysql"), Some("proved")), "{case}");
    assert_eq!(run_plan(mysql, &[])["s_bucket"], "error", "a proof that names no dialect is not one of a MySQL plan");
    let unknown = r#"{"schemas": [], "queries": [{"scan": 0}, {"scan": 1}], "dialect": "oracle"}"#;
    let case = run_plan(unknown, &[("FAKE_SS_DIALECT", "oracle")]);
    assert_eq!(case["status"], "error", "{case}");
    assert!(case["message"].as_str().unwrap_or("").contains("unknown-dialect:oracle"), "{case}");
    assert!(case.get("s_bucket").is_none_or(|b| b != "proved"), "{case}");
    // No field at all is PostgreSQL, as every plan was before there was one.
    let case = run_plan(r#"{"schemas": [], "queries": [{"scan": 0}, {"scan": 1}]}"#, &[]);
    assert_eq!((case.get("dialect"), case["s_bucket"].as_str()), (None, Some("proved")), "{case}");
}

/// QED reads a REAL `+` as the real numbers' addition, and a PostgreSQL `numeric` has `NaN` (#234):
/// it is asked about a copy of the plan in which that arithmetic is a function, and its answer is
/// the case's, under the case's own name. A MySQL plan, whose REAL is a `DECIMAL`, and a plan with
/// no such arithmetic are handed over as they are.
#[test]
fn qed_is_asked_about_numeric_arithmetic_as_a_function() {
    let f = Fakes::new();
    let plan = f.path().join("plan.json");
    let seen = f.path().join("seen.json");
    let keep = f.path().join("kept");
    let run_plan = |text: &str| {
        std::fs::write(&plan, text).unwrap();
        let _ = std::fs::remove_file(&seen);
        let out = f.path().join("plan-report.json");
        let argv: Vec<String> = [
            "--expect",
            "report-only",
            "--axes",
            "frontend,qed",
            "-j",
            "1",
            "--no-retry",
            "--frontend",
            &f.frontend.to_string_lossy(),
            "--prover",
            &f.prover.to_string_lossy(),
            "--keep",
            &keep.to_string_lossy(),
            "--json",
            &out.to_string_lossy(),
            &plan.to_string_lossy(),
        ]
        .iter()
        .map(|x| s(x))
        .collect();
        let ran = run(f.path(), &argv, &[("FAKE_QED", "proved"), ("FAKE_QED_SEEN", &seen.to_string_lossy())]);
        assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
        let v: serde_json::Value = serde_json::from_str(&read(&out)).unwrap();
        v["cases"][0].clone()
    };
    // The one case's directory under `--keep`.
    let kept = |name: &str| std::fs::read_dir(&keep).unwrap().next().unwrap().unwrap().path().join(name);
    let sum = |dialect: &str| {
        format!(
            r#"{{"schemas": [], "queries": [{{"filter": {{"condition": {{"operator": ">", "operand": [{{"operator": "+", "operand": [{{"column": 1, "type": "REAL"}}, {{"column": 0, "type": "INTEGER"}}], "type": "REAL"}}, {{"column": 1, "type": "REAL"}}], "type": "BOOLEAN"}}, "source": {{"scan": 0}}}}}}, {{"scan": 0}}]{dialect}}}"#
        )
    };

    // `amt + n > amt`: the prover sees a function of the two, the integer first by its text.
    let case = run_plan(&sum(""));
    assert_eq!(case["status"], "provable", "{case}");
    let asked = read(&seen);
    assert!(asked.contains("q_arith_add_integer_real") && !asked.contains(r#""+""#), "{asked}");
    assert!(asked.contains(r#""operator":">""#), "the comparison is still QED's to read: {asked}");
    // The kept directory has the plan as it was lowered, the copy QED read, and one answer.
    assert_eq!(read(&kept("plan.json")), sum(""));
    assert_eq!(read(&kept("plan.qed.json")), asked);
    assert!(kept("plan.result").exists() && !kept("plan.qed.result").exists());

    // MySQL's `DECIMAL` has no such value, and its plan is QED's as it is written.
    let case = run_plan(&sum(r#", "dialect": "mysql""#));
    assert_eq!((case["status"].as_str(), case["dialect"].as_str()), (Some("provable"), Some("mysql")), "{case}");
    assert_eq!(read(&seen), sum(r#", "dialect": "mysql""#));
    assert!(!kept("plan.qed.json").exists());

    // Integer arithmetic is QED's own.
    let ints = sum("").replace("REAL", "INTEGER");
    assert_eq!(run_plan(&ints)["status"], "provable");
    assert_eq!(read(&seen), ints);
}

/// sqleq-lean reads the pair file itself, as PostgreSQL: a pair written in MySQL is not handed to
/// it, and its answer there is `unsupported`.
#[test]
fn lean_is_not_asked_about_a_pair_written_in_mysql() {
    let f = Fakes::new();
    let lean_argv = f.path().join("lean.argv");
    let la = lean_argv.to_string_lossy().into_owned();
    let env = [("FAKE_LEAN", "proved-gather"), ("FAKE_LEAN_ARGV", la.as_str())];
    std::fs::write(&f.case, pair(&NEQ_OK, &[MYSQL])).unwrap();
    let modes: [&[&str]; 2] = [&[], &["--portfolio"]];
    for extra in modes {
        let _ = std::fs::remove_file(&lean_argv);
        let (ran, report) = reported(&f, "lean", extra, &env);
        assert_eq!(ran.code, 0, "{extra:?}: {}{}", ran.out, ran.err);
        let case = &report["cases"][0];
        assert_eq!(case["l_verdict"], "unsupported", "{extra:?}: {case}");
        assert!(case["l_reason"].as_str().unwrap_or("").contains("written in mysql"), "{extra:?}: {case}");
        assert!(!lean_argv.exists(), "{extra:?}: sqleq-lean was run");
    }
    // The same pair without the header is PostgreSQL's, and Lean's to answer.
    std::fs::write(&f.case, pair(&NEQ_OK, &[])).unwrap();
    let (_, report) = reported(&f, "lean", &[], &env);
    assert_eq!(report["cases"][0]["l_verdict"], "proved-gather", "{report}");
}

/// What a dialect cannot go with is refused before a case runs, exit 2.
#[test]
fn a_dialect_that_cannot_be_honoured_is_a_setup_error() {
    let f = Fakes::new();
    let fe = f.frontend.to_string_lossy().into_owned();
    let case = f.case.to_string_lossy().into_owned();
    let go = |argv: &[&str]| run(f.path(), &argv.iter().map(|x| s(x)).collect::<Vec<_>>(), &[]);
    // A pin is about the pair as its own file's dialect reads it.
    std::fs::write(&f.case, pair(&NEQ_OK, &[])).unwrap();
    let ran = go(&["--expect", "pinned", "--axes", "frontend", "--frontend", &fe, "--dialect", "mysql", &case]);
    assert_eq!(ran.code, 2, "{}{}", ran.out, ran.err);
    assert!(ran.err.contains("`-- dialect:` header"), "{}", ran.err);
    // A corpus row is read by each backend's corpus mode, as PostgreSQL.
    let corpus = f.path().join("rows.csv");
    std::fs::write(&corpus, "\"SELECT 1\",\"SELECT 1\",\"\"\n").unwrap();
    let corpus = corpus.to_string_lossy().into_owned();
    let ran =
        go(&["--expect", "report-only", "--axes", "frontend", "--frontend", &fe, "--dialect", "mysql", "--corpus", &corpus]);
    assert_eq!(ran.code, 2, "{}{}", ran.out, ran.err);
    assert!(ran.err.contains("corpus"), "{}", ran.err);
    // A header that names no dialect is not read as PostgreSQL: which engine judges the pair hangs
    // on it.
    std::fs::write(&f.case, pair(&NEQ_OK, &["-- dialect: MySQL"])).unwrap();
    let ran = go(&["--expect", "report-only", "--axes", "frontend", "--frontend", &fe, &case]);
    assert_eq!(ran.code, 2, "{}{}", ran.out, ran.err);
    assert!(ran.err.contains("`dialect: MySQL` is not one of postgres, mysql"), "{}", ran.err);
    let ran = go(&["--expect", "report-only", "--axes", "frontend", "--frontend", &fe, "--dialect", "oracle", &case]);
    assert_eq!(ran.code, 2, "{}{}", ran.out, ran.err);
}

/// A benchmark suite holds pairs in dialects there is no reading of. Such a pair is passed over
/// with a note, and is read only when the run says as which dialect; a pin is never passed over.
#[test]
fn a_pair_in_a_dialect_there_is_no_reading_of_is_passed_over() {
    let f = Fakes::new();
    let log = f.argv_log.to_string_lossy().into_owned();
    let env = [("FAKE_ARGV", log.as_str())];
    let spark = pair(&NEQ_OK, &["-- dialect: spark", "-- id: made/one", "-- note: a suite's own keys"]);
    // Alone, nothing is left to run.
    std::fs::write(&f.case, &spark).unwrap();
    let (ran, _) = reported(&f, "frontend", &[], &env);
    assert_eq!(ran.code, 2, "{}{}", ran.out, ran.err);
    assert!(ran.err.contains("1 case(s) are written in a dialect sqleq-check has no reading of"), "{}", ran.err);
    assert!(ran.err.contains("(spark 1)") && ran.err.contains("every input"), "{}", ran.err);
    assert!(!f.argv_log.exists(), "no case runs");
    // Read as PostgreSQL when the run says so.
    let (ran, report) = reported(&f, "frontend", &["--other-dialects-as", "postgres"], &env);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    assert_eq!(report["cases"].as_array().map(Vec::len), Some(1), "{report}");
    assert!(f.argv_log.exists(), "the case runs");
    // The frontend reads the header too (#509), and has no reading of `spark` either: it is told
    // what the run reads the pair as, PostgreSQL included.
    assert!(read(&f.argv_log).contains("--dialect postgres"), "{}", read(&f.argv_log));
    for as_ in ["mysql", "sqlite"] {
        let _ = std::fs::remove_file(&f.argv_log);
        let (ran, report) = reported(&f, "frontend", &["--other-dialects-as", as_], &env);
        assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
        assert!(read(&f.argv_log).contains(&format!("--dialect {as_}")), "{}", read(&f.argv_log));
        assert_eq!(report["cases"][0]["dialect"], as_, "{report}");
    }
    // sqleq-lean reads the header as well: the file it is handed is one the run reads as
    // PostgreSQL, and it is told so.
    let lean_argv = f.path().join("lean.argv");
    let la = lean_argv.to_string_lossy().into_owned();
    let lean_env = [("FAKE_LEAN", "proved-gather"), ("FAKE_LEAN_ARGV", la.as_str())];
    let (ran, report) = reported(&f, "lean", &["--other-dialects-as", "postgres"], &lean_env);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    assert_eq!(report["cases"][0]["l_verdict"], "proved-gather", "{report}");
    assert!(read(&lean_argv).contains("--other-dialects-as postgres"), "{}", read(&lean_argv));
    // A pair with no such header is lowered by the command it always was.
    let _ = std::fs::remove_file(&f.argv_log);
    std::fs::write(&f.case, pair(&NEQ_OK, &[])).unwrap();
    let (ran, _) = reported(&f, "frontend", &["--other-dialects-as", "postgres"], &env);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    assert!(!read(&f.argv_log).contains("--dialect"), "{}", read(&f.argv_log));
    std::fs::write(&f.case, &spark).unwrap();
    let _ = std::fs::remove_file(&f.argv_log);
    // Beside a pair that is read, it is passed over and the other runs.
    let go = |argv: &[&str]| run(f.path(), &argv.iter().map(|x| s(x)).collect::<Vec<_>>(), &env);
    let suite = f.path().join("suite");
    std::fs::create_dir(&suite).unwrap();
    std::fs::write(suite.join("spark.sql"), &spark).unwrap();
    std::fs::write(suite.join("plain.sql"), pair(&NEQ_OK, &[])).unwrap();
    let fe = f.frontend.to_string_lossy().into_owned();
    let dir = suite.to_string_lossy().into_owned();
    let out = f.path().join("two.json").to_string_lossy().into_owned();
    let ran = go(&["--expect", "report-only", "--axes", "frontend", "--frontend", &fe, "--json", &out, &dir]);
    assert!(ran.err.contains("(spark 1)") && !ran.err.contains("every input"), "{}", ran.err);
    let report: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(report["cases"].as_array().map(Vec::len), Some(1), "{report}");
    // A pin is judged, never passed over, and a pinned run takes no reading from a flag.
    let case = f.case.to_string_lossy().into_owned();
    let ran = go(&["--expect", "pinned", "--axes", "frontend", "--frontend", &fe, &case]);
    assert_eq!(ran.code, 2, "{}{}", ran.out, ran.err);
    assert!(ran.err.contains("`dialect: spark` is a dialect there is no reading of"), "{}", ran.err);
    let ran =
        go(&["--expect", "pinned", "--axes", "frontend", "--frontend", &fe, "--other-dialects-as", "postgres", &case]);
    assert_eq!(ran.code, 2, "{}{}", ran.out, ran.err);
    assert!(ran.err.contains("--other-dialects-as reads pair files of a report-only run"), "{}", ran.err);
}

/// A line that names a dialect and is not the header the reader takes is not a comment to skip: the
/// pair would be lowered as PostgreSQL and judged by PostgreSQL, whatever its author wrote it for.
#[test]
fn a_line_that_names_a_dialect_and_is_not_the_header_is_a_setup_error() {
    let f = Fakes::new();
    let log = f.argv_log.to_string_lossy().into_owned();
    let env = [("FAKE_ARGV", log.as_str())];
    let body = pair(&NEQ_OK, &[]);
    for (text, line) in [
        (format!("-- Dialect: mysql\n{body}"), 1),
        (format!("--dialect: mysql\n{body}"), 1),
        (format!("-- dialect:mysql\n{body}"), 1),
        (format!("-- dialect : mysql\n{body}"), 1),
        (format!("-- dialect = mysql\n{body}"), 1),
        (format!("--\tdialect: mysql\n{body}"), 1),
        (format!("  -- dialect: mysql\n{body}"), 1),
        (format!("/* dialect: mysql */\n{body}"), 1),
        (format!("# dialect: mysql\n{body}"), 1),
        // Below the first statement, and a second time.
        (format!("{body}-- dialect: mysql\n"), body.lines().count() + 1),
        (format!("-- dialect: mysql\n-- dialect: postgres\n{body}"), 2),
    ] {
        std::fs::write(&f.case, &text).unwrap();
        for flag in [&[][..], &["--dialect", "mysql"][..]] {
            let _ = std::fs::remove_file(&f.argv_log);
            let (ran, _) = reported(&f, "frontend", flag, &env);
            assert_eq!(ran.code, 2, "{text:?}: {}{}", ran.out, ran.err);
            let said = format!("line {line} names a dialect and is not the header that is read");
            assert!(ran.err.contains(&said), "{text:?}: {}", ran.err);
            assert!(!f.argv_log.exists(), "{text:?}: no case runs");
        }
    }
    // Prose about a dialect, and a column of that name, are neither.
    for text in [
        format!("-- The dialect: see below. Dialect notes: none.\n-- dialect: mysql\n{body}"),
        format!("-- dialect: mysql\n{body}-- where a # dialect = 1 and a - dialect = 2 are expressions\n"),
    ] {
        let _ = std::fs::remove_file(&f.argv_log);
        std::fs::write(&f.case, &text).unwrap();
        let (ran, report) = reported(&f, "frontend", &[], &env);
        assert_eq!(ran.code, 0, "{text:?}: {}{}", ran.out, ran.err);
        assert!(read(&f.argv_log).contains("--dialect mysql"), "{text:?}");
        assert_eq!(report["cases"][0]["dialect"], "mysql", "{text:?}");
    }
}

/// What a frontend, a sqleq-solver and a sqleq-cvc5 say of a pair the frontend lowers under the
/// gather rule: the plan names the binding, and each driver echoes it.
const BOUND: [(&str, &str); 5] = [
    ("FAKE_FE_BINDING", "gather"),
    ("FAKE_SS", "EQ"),
    ("FAKE_SS_BINDING", "gather"),
    ("FAKE_CVC5", "EQ"),
    ("FAKE_CVC5_BINDING", "gather"),
];

/// The gather rule in the provers. `sqleq-check` asks the frontend to lower a pair of that rule's
/// shape under it, reads the binding the plan names, and words every claim on the case by it: a
/// proof is `proved-gather`, of the pair the rule binds and not of the pair with `$N` bound alike.
/// A driver that does not echo the plan's binding never knew which pair it answered about, and its
/// claim is an error.
#[test]
fn a_claim_on_a_plan_lowered_under_the_gather_rule_says_so() {
    let f = Fakes::new();
    let log = f.argv_log.to_string_lossy().into_owned();
    std::fs::write(&f.case, pair(&EQ_OK, &[])).unwrap();
    let go = |axes: &str, env: &[(&str, &str)]| {
        let _ = std::fs::remove_file(&f.argv_log);
        let mut all = vec![("FAKE_ARGV", log.as_str())];
        all.extend_from_slice(env);
        let (ran, report) = reported(&f, axes, &[], &all);
        assert_eq!(ran.code, 0, "{env:?}: {}{}", ran.out, ran.err);
        (ran, report["cases"][0].clone())
    };
    let all = "frontend,sqleq-solver,cvc5";
    let (ran, c) = go(all, &BOUND);
    assert!(read(&f.argv_log).lines().next().is_some_and(|l| l.contains("--gather")), "{}", read(&f.argv_log));
    assert_eq!(c["binding"], "gather", "{c}");
    assert_eq!((c["s_bucket"].as_str(), c["c_bucket"].as_str()), (Some("proved-gather"), Some("proved-gather")), "{c}");
    assert!(ran.out.contains("the pair the gather rule binds"), "the report says what the word means\n{}", ran.out);

    // A driver that names no binding: an error, and a note that says which pair each is about.
    let (_, c) = go(all, &[("FAKE_FE_BINDING", "gather"), ("FAKE_SS", "EQ"), ("FAKE_CVC5", "EQ")]);
    assert_eq!((c["s_bucket"].as_str(), c["c_bucket"].as_str()), (Some("error"), Some("error")), "{c}");
    for note in [&c["s_note"], &c["c_note"]] {
        let note = note.as_str().unwrap_or("");
        assert!(note.contains("under `$N` bound alike") && note.contains("under the gather rule"), "{note}");
    }
    // What is no claim is left as it is; a model is a claim, of the plan.
    let unsaid = [("FAKE_FE_BINDING", "gather"), ("FAKE_SS", "NEQ"), ("FAKE_CVC5", "NEQ")];
    let (_, c) = go(all, &unsaid);
    assert_eq!((c["s_bucket"].as_str(), c["c_bucket"].as_str()), (Some("no-proof"), Some("error")), "{c}");
    let said = [("FAKE_FE_BINDING", "gather"), ("FAKE_SS", "NEQ"), ("FAKE_CVC5", "NEQ"), ("FAKE_CVC5_BINDING", "gather")];
    let (_, c) = go(all, &said);
    assert_eq!(c["c_bucket"], "model", "a model has no word of its own under the rule\n{c}");

    // The other way round: a plan with `$N` bound alike, answered as one lowered under the rule.
    let (_, c) = go(all, &BOUND[1..]);
    assert!(c.get("binding").is_none(), "{c}");
    assert_eq!((c["s_bucket"].as_str(), c["c_bucket"].as_str()), (Some("error"), Some("error")), "{c}");
    // And a binding a driver has a name for that this build has not.
    let other = [("FAKE_FE_BINDING", "gather"), ("FAKE_SS", "EQ"), ("FAKE_SS_BINDING", "scatter")];
    assert_eq!(go(FE_SS, &other).1["s_bucket"], "error");
    // Where neither names one, every word is the one of before.
    let (ran, c) = go(all, &[("FAKE_SS", "EQ"), ("FAKE_CVC5", "EQ")]);
    assert_eq!((c["s_bucket"].as_str(), c["c_bucket"].as_str()), (Some("proved"), Some("proved")), "{c}");
    assert!(!ran.out.contains("gather"), "{}", ran.out);

    // The rule is stated of PostgreSQL: a pair written in another dialect is not asked for under it.
    std::fs::write(&f.case, pair(&EQ_OK, &[MYSQL])).unwrap();
    let (_, c) = go(FE_SS, &[("FAKE_FE_BINDING", "gather"), ("FAKE_SS", "EQ"), ("FAKE_SS_DIALECT", "mysql")]);
    assert!(!read(&f.argv_log).contains("--gather"), "{}", read(&f.argv_log));
    assert!(c.get("binding").is_none(), "{c}");
    assert_eq!(c["s_bucket"], "proved", "{c}");
}

/// A proof under the gather rule is no proof of the pair: the default policy, which asks that every
/// pair be proved, fails on it.
#[test]
fn a_proof_under_the_gather_rule_fails_the_default_policy() {
    let f = Fakes::new();
    let log = f.argv_log.to_string_lossy().into_owned();
    std::fs::write(&f.case, pair(&EQ_OK, &[])).unwrap();
    let out = f.path().join("out.json");
    let go = |env: &[(&str, &str)]| {
        let mut argv: Vec<String> = ["--axes", FE_SS, "-j", "1"].iter().map(|x| s(x)).collect();
        for (flag, bin) in [("--frontend", &f.frontend), ("--sqleq-solver-bin", &f.solver), ("--json", &out)] {
            argv.extend([s(flag), bin.to_string_lossy().into_owned()]);
        }
        argv.push(f.case.to_string_lossy().into_owned());
        let mut all = vec![("FAKE_ARGV", log.as_str())];
        all.extend_from_slice(env);
        let ran = run(f.path(), &argv, &all);
        let report: serde_json::Value = serde_json::from_str(&read(&out)).unwrap();
        (ran, report["cases"][0]["s_bucket"].clone())
    };
    let (ran, bucket) = go(&BOUND[..3]);
    assert_eq!((ran.code, bucket.as_str()), (1, Some("proved-gather")), "{}{}", ran.out, ran.err);
    let (ran, bucket) = go(&[("FAKE_SS", "EQ")]);
    assert_eq!((ran.code, bucket.as_str()), (0, Some("proved")), "{}{}", ran.out, ran.err);
}

/// The pins of a pair the frontend lowers under the gather rule are the words the axes say of it.
/// None is evidence for the pair's truth, which Lean's proof or an `argument:` still has to give;
/// each is a false proof where the pair is not equivalent under the rule.
#[test]
fn a_proof_under_the_gather_rule_is_pinned_as_one_and_is_evidence_for_no_truth() {
    let f = Fakes::new();
    let r = Run { f: &f, ss: "EQ", fuzz: "NO-COUNTEREXAMPLE-GATHER" };
    let all = "frontend,fuzz,sqleq-solver,cvc5";
    let gather = "-- binding: gather";
    std::fs::write(&f.case, pair(&EQ_OK, &[gather])).unwrap();
    assert_eq!(r.main_env(&[], all, &BOUND).code, 1, "unpinned");
    let ran = r.main_env(&["--bless"], all, &BOUND);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let blessed = read(&f.case);
    for line in [
        "-- expect frontend: emit-gather\n",
        "-- expect fuzz: no-counterexample-gather\n",
        "-- expect sqleq-solver: proved-gather\n",
        "-- expect cvc5: proved-gather\n",
    ] {
        assert!(blessed.contains(line), "{line} in {blessed}");
    }
    let ran = r.main_env(&[], all, &BOUND);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    // The pair keeps its `argument:`: no word of the three is a proof of it.
    std::fs::write(&f.case, blessed.replace("-- argument: because\n", "")).unwrap();
    let ran = r.main_env(&[], all, &BOUND);
    assert_eq!(ran.code, 1, "{}{}", ran.out, ran.err);
    let said = format!("{}{}", ran.out, ran.err);
    assert!(said.contains("an equivalent pair needs `expect lean: proved-gather` or an `argument:`"), "{said}");

    // On a pair that is not equivalent under the rule each is a false proof, which bless does not pin.
    let text = pair(&NEQ_OK, &[gather, "-- expect frontend: emit-gather"]);
    std::fs::write(&f.case, &text).unwrap();
    let ran = r.main_env(&[], "frontend,sqleq-solver,cvc5", &BOUND);
    assert_eq!(ran.code, 1, "{}{}", ran.out, ran.err);
    assert!(ran.out.matches("‼ proved-gather").count() >= 2, "both provers\n{}", ran.out);
    assert_eq!(r.main_env(&["--bless"], "frontend,sqleq-solver,cvc5", &BOUND).code, 1);
    assert_eq!(read(&f.case), text, "bless must not touch an invariant");
    // The frontend's finding that the pair the rule binds is one plan twice would be one too; its
    // `emit-gather` claims nothing, and with the provers silent the pair passes.
    let quiet = Run { ss: "NEQ", ..r };
    let ran = quiet.main_env(&[], FE_SS, &BOUND[..1]);
    assert_eq!(ran.code, 1, "sqleq-solver is unpinned\n{}{}", ran.out, ran.err);
    assert_eq!(quiet.main_env(&["--bless"], FE_SS, &BOUND[..1]).code, 0);
    assert!(read(&f.case).contains("-- expect sqleq-solver: no-proof\n"), "{}", read(&f.case));

    // Of a pair whose truth is stated with `$N` bound alike the word contradicts nothing: it is
    // about another relation between the two sides' parameters, and is pinned as what was said.
    std::fs::write(&f.case, pair(&NEQ_OK, &[])).unwrap();
    let ran = r.main_env(&["--bless"], FE_SS, &BOUND);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    assert!(read(&f.case).contains("-- expect sqleq-solver: proved-gather\n"), "{}", read(&f.case));
}

/// A `.json` plan names the binding it was lowered under, and is read as it says. A plan under a
/// binding this build has no name for is handed to no prover: what a proof of it would say of the
/// pair is not known. The QED prover reads no binding, and is not asked about a plan that names one.
#[test]
fn a_plan_handed_in_is_read_under_the_binding_it_names() {
    let f = Fakes::new();
    let log = f.argv_log.to_string_lossy().into_owned();
    let plan = f.path().join("plan.json");
    let seen = f.path().join("seen.json");
    let run_plan = |text: &str, axes: &str, env: &[(&str, &str)]| {
        std::fs::write(&plan, text).unwrap();
        let _ = std::fs::remove_file(&seen);
        let out = f.path().join("plan-report.json");
        let argv: Vec<String> = [
            "--expect",
            "report-only",
            "--axes",
            axes,
            "-j",
            "1",
            "--no-retry",
            "--frontend",
            &f.frontend.to_string_lossy(),
            "--sqleq-solver-bin",
            &f.solver.to_string_lossy(),
            "--prover",
            &f.prover.to_string_lossy(),
            "--json",
            &out.to_string_lossy(),
            &plan.to_string_lossy(),
        ]
        .iter()
        .map(|x| s(x))
        .collect();
        let seen = seen.to_string_lossy().into_owned();
        let mut all =
            vec![("FAKE_ARGV", log.as_str()), ("FAKE_SS", "EQ"), ("FAKE_QED", "proved"), ("FAKE_QED_SEEN", seen.as_str())];
        all.extend_from_slice(env);
        let ran = run(f.path(), &argv, &all);
        assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
        let v: serde_json::Value = serde_json::from_str(&read(&out)).unwrap();
        v["cases"][0].clone()
    };
    let echo = [("FAKE_SS_BINDING", "gather")];
    let bound = r#"{"schemas": [], "queries": [{"scan": 0}, {"scan": 1}], "binding": "gather"}"#;
    let case = run_plan(bound, FE_SS, &echo);
    assert_eq!((case["binding"].as_str(), case["s_bucket"].as_str()), (Some("gather"), Some("proved-gather")), "{case}");
    assert_eq!(run_plan(bound, FE_SS, &[])["s_bucket"], "error", "a proof that names no binding is not one of this plan");
    // A binding with no name here, and a field that is no name.
    for unread in [r#""scatter""#, "7", "null"] {
        let text = format!(r#"{{"schemas": [], "queries": [{{"scan": 0}}, {{"scan": 1}}], "binding": {unread}}}"#);
        let case = run_plan(&text, FE_SS, &echo);
        assert_eq!(case["status"], "error", "{case}");
        assert!(case["message"].as_str().unwrap_or("").contains("a binding this build does not read"), "{case}");
        assert!(case.get("s_bucket").is_none_or(|b| b != "proved" && b != "proved-gather"), "{case}");
    }
    // No field at all is `$N` bound alike, as every plan was before there was one.
    let plain = r#"{"schemas": [], "queries": [{"scan": 0}, {"scan": 1}]}"#;
    let case = run_plan(plain, FE_SS, &[]);
    assert_eq!((case.get("binding"), case["s_bucket"].as_str()), (None, Some("proved")), "{case}");

    // The QED prover is handed the plan with `$N` bound alike, and not the one lowered under the rule.
    let case = run_plan(plain, "frontend,qed", &[]);
    assert_eq!(case["status"], "provable", "{case}");
    assert!(seen.exists(), "QED was not asked about a plain plan");
    let case = run_plan(bound, "frontend,qed", &[]);
    assert_eq!(case["status"], "lowered", "{case}");
    assert!(case["qed_unasked"].as_str().unwrap_or("").contains("the gather rule"), "{case}");
    assert!(!seen.exists(), "QED was asked about a plan lowered under the gather rule");
}
