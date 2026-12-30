// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The report names only the axes that ran: sqleq-solver as the run's prover, a portfolio
//! `proved by` line over the provers asked, and the engine sqleq-fuzz runs on.

mod common;

use common::*;

/// Run the binary on one pair whose two sides lower to different plans (`trivial: false`), with
/// every stand-in backend passed explicitly and `env` set; the run must pass.
fn check(args: &[&str], env: &[(&str, &str)]) -> Ran {
    let ran = run_check(args, env);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    ran
}

/// [`check`], whatever the exit code.
fn run_check(args: &[&str], env: &[(&str, &str)]) -> Ran {
    let f = Fakes::new();
    std::fs::write(&f.case, pair(&EQ_OK, &[])).unwrap();
    let mut argv: Vec<String> = vec![s("-j"), s("1")];
    for (flag, bin) in [
        ("--frontend", &f.frontend),
        ("--sqleq-solver-bin", &f.solver),
        ("--cvc5-bin", &f.cvc5),
        ("--fuzz-bin", &f.fuzz),
    ] {
        argv.extend([s(flag), bin.to_string_lossy().into_owned()]);
    }
    argv.extend(args.iter().map(|x| s(x)));
    argv.push(f.case.to_string_lossy().into_owned());
    let log = f.argv_log.to_string_lossy().into_owned();
    let mut all: Vec<(&str, &str)> = vec![("FAKE_ARGV", &log), ("FAKE_FUZZ", "NO-COUNTEREXAMPLE")];
    all.extend_from_slice(env);
    run(f.path(), &argv, &all)
}

/// The lines of `out` that start with `prefix`.
fn lines<'a>(out: &'a str, prefix: &str) -> Vec<&'a str> {
    out.lines().filter(|l| l.starts_with(prefix)).collect()
}

#[test]
fn by_default_sqleq_solver_is_the_prover() {
    let ran = check(&["--expect", "report-only"], &[("FAKE_SS", "EQ")]);
    assert_eq!(lines(&ran.out, "  Prover"), ["  Prover  — sqleq-solver, over the lowered IR"], "{}", ran.out);
    // Its buckets, its proved line, and its `capability` on the pairs that differ.
    assert_eq!(lines(&ran.out, "  proved "), ["  proved                     1", "  proved        1/1  (100.0%)"], "{}", ran.out);
    assert_eq!(
        lines(&ran.out, "  capability"),
        ["  capability    1/1  (100.0%)   pairs whose two queries differ"],
        "{}",
        ran.out
    );
    assert!(ran.out.contains("`no-proof` is not a refutation"), "{}", ran.out);
    // cvc5 was not asked, so the report has no section of its own for it.
    assert!(!ran.out.contains("cvc5"), "{}", ran.out);
}

#[test]
fn a_prover_that_proves_nothing_says_so() {
    let ran = check(&["--expect", "report-only", "--axes", "frontend,sqleq-solver"], &[("FAKE_SS", "NEQ")]);
    assert_eq!(lines(&ran.out, "  proved "), ["  proved        0/1  (0.0%)"], "{}", ran.out);
    assert_eq!(
        lines(&ran.out, "  capability"),
        ["  capability    0/1  (0.0%)   pairs whose two queries differ"],
        "{}",
        ran.out
    );
    assert_eq!(lines(&ran.out, "  no-proof "), ["  no-proof                   1"], "{}", ran.out);
}

#[test]
fn a_portfolio_of_one_prover_credits_only_it() {
    let ran =
        check(&["--portfolio", "--expect", "report-only", "--axes", "frontend,sqleq-solver"], &[("FAKE_SS", "EQ")]);
    assert_eq!(lines(&ran.out, "  proved by"), ["  proved by     sqleq-solver 1"], "{}", ran.out);
    assert!(!ran.out.contains("cvc5 alone"), "{}", ran.out);

    let ran = check(&["--portfolio", "--expect", "report-only", "--axes", "frontend,cvc5"], &[("FAKE_CVC5", "EQ")]);
    assert_eq!(lines(&ran.out, "  proved by"), ["  proved by     cvc5 1"], "{}", ran.out);
    assert!(!ran.out.contains("sqleq-solver alone"), "{}", ran.out);
}

/// The control: with both provers asked, the proofs are split three ways.
#[test]
fn a_portfolio_of_both_provers_splits_the_proofs_three_ways() {
    let ran = check(
        &["--portfolio", "--expect", "report-only", "--axes", "frontend,sqleq-solver,cvc5"],
        &[("FAKE_SS", "EQ"), ("FAKE_CVC5", "EQ")],
    );
    assert_eq!(
        lines(&ran.out, "  proved by"),
        ["  proved by     sqleq-solver alone 0 · cvc5 alone 0 · both 1"],
        "{}",
        ran.out
    );
}

#[test]
fn the_fuzz_section_names_the_engine_it_runs_on() {
    let ran = check(&["--expect", "report-only", "--axes", "fuzz"], &[]);
    assert_eq!(
        lines(&ran.out, "  Fuzz axis"),
        ["  Fuzz axis  — sqleq-fuzz, random instances in PostgreSQL"],
        "{}",
        ran.out
    );
    assert!(!ran.out.contains("DuckDB"), "{}", ran.out);
}

/// The default policy reads sqleq-solver: a proved pair exits 0, a `no-proof` exits 1.
#[test]
fn the_default_policy_reads_sqleq_solver() {
    assert_eq!(run_check(&[], &[("FAKE_SS", "EQ")]).code, 0);
    assert_eq!(run_check(&[], &[("FAKE_SS", "NEQ")]).code, 1);
}

/// Asking cvc5 beside it never changes the exit code: outside `--portfolio` its proof cannot pass a
/// pair sqleq-solver did not prove, nor its silence fail one sqleq-solver did. Adding an axis must
/// not be able to turn a red run green.
#[test]
fn asking_cvc5_never_changes_the_exit_code() {
    assert_eq!(run_check(&["--cvc5"], &[("FAKE_SS", "NEQ"), ("FAKE_CVC5", "EQ")]).code, 1);
    assert_eq!(run_check(&["--cvc5"], &[("FAKE_SS", "EQ"), ("FAKE_CVC5", "UNKNOWN")]).code, 0);
}

/// With `--axes` leaving sqleq-solver out there is no prover for the policy to read, which is a
/// setup error that names the one it reads, and not a run that passes or fails on nothing.
#[test]
fn without_sqleq_solver_the_default_policy_is_a_setup_error() {
    for axes in ["frontend", "frontend,cvc5", "frontend,fuzz"] {
        let ran = run_check(&["--axes", axes], &[("FAKE_CVC5", "EQ")]);
        assert_eq!(ran.code, 2, "{axes}: {}{}", ran.out, ran.err);
        assert!(ran.err.contains("--expect equivalent is a policy on the run's prover, sqleq-solver"), "{axes}: {}", ran.err);
    }
}
