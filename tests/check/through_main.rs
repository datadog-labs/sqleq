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
        (vec!["--expect", "pinned", "--axes", "sqleq-solver,sqlsolver-jvm"], &f.case),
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
        (vec!["--sqleq-solver", "--sqlsolver-jvm"], &f.case),
        // The JVM fork takes sqleq-solver's place, and never decides `--expect equivalent`.
        (vec!["--sqlsolver-jvm"], &f.case),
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
        ("echo NOT-EQUIVALENT-GATHER; echo 'counterexample: $1=0'", ("counterexample-gather", "$1=0")),
        ("echo NO-COUNTEREXAMPLE-GATHER", ("no-counterexample-gather", "")),
        ("echo 'NOT-COMPARABLE:gather: generated cells'", ("not-comparable", "gather: generated cells")),
        ("echo 'PARAM-MISALIGNED:$1 vs $2'", ("param-misaligned", "$1 vs $2")),
        ("echo 'ERROR:Binder Error'", ("error", "Binder Error")),
        ("echo boom >&2; exit 1", ("error", "boom")),
    ];
    for (i, (body, (word, note))) in rows.iter().enumerate() {
        let fake = exe(&f.path().join(format!("fz{i}")), &format!("{body}\n"));
        let path = case.to_string_lossy();
        let a = spawning(|| sqleq::check::axes::fuzz::fuzz_one(&fake.to_string_lossy(), Pair::File(&path), 10.0, 0));
        assert_eq!((a.word.as_str(), a.note.as_str()), (*word, *note), "{body}");
        // The default seed is not written out, so a default run's record is the one it always was.
        assert!(a.raw.iter().all(|r| r.get("seed").is_none()), "{body}: {:?}", a.raw);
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
