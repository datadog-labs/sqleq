// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! Portfolio solving: every backend at once on each case, under one deadline, and one verdict.
//!
//! `--portfolio` starts sqleq-fuzz and Lean on a case the moment it is picked up, beside the
//! frontend, and the QED prover, sqleq-solver, cvc5 and cvc5-bounded as soon as the frontend has
//! lowered and packaged the pair. Every one of them gets whatever is left of the case's `--timeout`, and what is still
//! running when it passes is killed with its process group. No backend is stopped because another
//! answered: a proof and a counterexample on the same pair is a soundness alarm in one of them, and
//! a run that stopped at the first answer could not see it.
//!
//! The verdict is read off the same per-axis words `--expect pinned` judges ([`crate::check::pinned`]),
//! through the suite's own tables of which word claims, evidences or refutes equivalence under
//! which parameter binding, so a new axis word needs no change here.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::Serialize;
use serde_json::Value;

use crate::ByDialect;
use crate::check::axes::{cvc5, fuzz, lean, solver};
use crate::check::case::{self, Case, Workdir, ERROR, LOWERED, PANIC, TIMEOUT as CASE_TIMEOUT};
use crate::check::discover::{Cvc5Driver, SsDriver};
use crate::check::inputs::{first_row_name, CorpusRow, Item};
use crate::check::suite::{self, ALARM_BINDINGS, AXES, GATHER, GATHER_COMPUTED, GATHER_GENERATED, INDEX};
use crate::check::util::tail;

/// A proof and a counterexample under the same binding: one of the two backends is wrong.
pub const ALARM: &str = "alarm";
/// sqleq-fuzz found an instance on which the two sides differ: in the rows they return, or, with
/// the same rows, in the order they return them in, where a query ends in an `ORDER BY` the other
/// side's list breaks (its `counterexample-order`, #474).
pub const NOT_EQUIVALENT: &str = "not-equivalent";
/// sqleq-fuzz found one under the gather rule, the binding Lean proves under: the arrays of the
/// `unnest` side built from the values of the `VALUES` side (docs/LEAN.md).
pub const NOT_EQUIVALENT_GATHER: &str = "not-equivalent-gather";
/// A prover proved it under index binding -- `$N` on one side is `$N` on the other -- or the
/// frontend found the two sides one query (`emit-reflexive`, or refused but `reflexive`).
pub const EQUIVALENT: &str = "equivalent";
/// The same, of a pair one of whose queries ends in an `ORDER BY` the frontend does not show the
/// same on both sides: the two queries return the same rows, and nothing shows they return them
/// in one order (#474). It rests on the `-unordered` words, and is not `equivalent`: under
/// `--expect equivalent` such a case fails.
pub const EQUIVALENT_UNORDERED: &str = "equivalent-unordered";
/// Only Lean proved it, under the gather rule: a different claim (docs/LEAN.md).
pub const EQUIVALENT_GATHER: &str = "equivalent-gather";
/// Only Lean proved it, under the gather rule's weaker generated form.
pub const EQUIVALENT_GATHER_GENERATED: &str = "equivalent-gather-generated";
/// Only Lean proved it, under the gather rule's weakest form: the `unnest` side is also given
/// what the `VALUES` side's cells computed.
pub const EQUIVALENT_GATHER_COMPUTED: &str = "equivalent-gather-computed";
/// Nothing decisive, and a backend was still running at the deadline: more time might decide it.
pub const TIMEOUT: &str = "timeout";
/// Nothing decisive, and every backend finished.
pub const UNDECIDED: &str = "undecided";
/// The index binding's verdicts come first, then the gather rule's: a case is read under the
/// binding every axis answers under before the one only some do.
pub const ORDER: [&str; 10] = [
    ALARM,
    NOT_EQUIVALENT,
    EQUIVALENT,
    EQUIVALENT_UNORDERED,
    NOT_EQUIVALENT_GATHER,
    EQUIVALENT_GATHER,
    EQUIVALENT_GATHER_GENERATED,
    EQUIVALENT_GATHER_COMPUTED,
    TIMEOUT,
    UNDECIDED,
];

/// Every verdict but these two says something about the pair.
pub fn decisive(v: &str) -> bool {
    v != TIMEOUT && v != UNDECIDED
}

/// What the portfolio made of one case.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Outcome {
    pub verdict: String,
    /// The axes the verdict rests on, in the order they answered.
    pub by: Vec<String>,
    /// The axes still running when the deadline passed.
    pub pending: Vec<String>,
    /// Axis -> seconds from the case's start to that backend's answer.
    pub done: BTreeMap<String, f64>,
    /// Seconds to the first answer the verdict rests on.
    pub first_s: Option<f64>,
    /// Whether this is the serial re-run of a case the parallel pass left undecided.
    pub retried: bool,
}

/// The verdict on one case from what each axis said (`observed`: axis -> (word, note), as
/// [`crate::check::pinned::observe`] reports it): the verdict, the axes it rests on (in canonical order),
/// and the axes cut off at the deadline.
pub fn verdict(observed: &HashMap<String, (String, String)>) -> (&'static str, Vec<String>, Vec<String>) {
    let word = |a: &str| observed.get(a).map(|(w, _)| w.as_str());
    let saying = |binding: &str, words: &dyn Fn(&str) -> &'static [&'static str]| -> Vec<String> {
        AXES.iter()
            .filter(|a| suite::axis_bindings(a).contains(&binding))
            .filter(|a| word(a).is_some_and(|w| words(a).contains(&w)))
            .map(|a| a.to_string())
            .collect()
    };
    let pending: Vec<String> =
        AXES.iter().filter(|a| word(a) == Some("timeout")).map(|a| a.to_string()).collect();
    // An answer can contradict another only under the binding both answer under: a Lean proof and
    // a fuzz counterexample found with `$N` bound alike are about different relations between the
    // two sides' parameters, and a Lean proof and a fuzz counterexample under the gather rule are
    // not. A cvc5 model refutes under the plan's own reading, where every prover's proof also
    // claims, so a proof and a model over one plan are an alarm; a fuzz `no-counterexample` is no
    // contradiction to it, since Postgres runs the pair under constraints the plan may lack.
    // A `-unordered` proof claims the same rows, which a counterexample or a model denies as it
    // does a plain one's. A counterexample in the order denies a plain proof alone: that is the
    // claim that the two lists are one, which a `-unordered` proof does not make.
    for b in ALARM_BINDINGS {
        let met = [
            (saying(b, &|a| suite::claims_rows(a, b)), saying(b, &|a| suite::refutes(a, b))),
            (saying(b, &|a| suite::claims_equivalent(a, b)), saying(b, &|a| suite::refutes_order(a, b))),
        ];
        for (claims, refuted) in met {
            if !claims.is_empty() && !refuted.is_empty() {
                let by =
                    AXES.iter().map(|a| a.to_string()).filter(|a| claims.contains(a) || refuted.contains(a)).collect();
                return (ALARM, by, pending);
            }
        }
    }
    let refuted = saying(INDEX, &|a| suite::refutes(a, INDEX));
    if !refuted.is_empty() {
        return (NOT_EQUIVALENT, refuted, pending);
    }
    // The same rows on that instance, as two lists: not one query for the other, whatever proved
    // the rows.
    let refuted = saying(INDEX, &|a| suite::refutes_order(a, INDEX));
    if !refuted.is_empty() {
        return (NOT_EQUIVALENT, refuted, pending);
    }
    let evidence = saying(INDEX, &|a| suite::evidence_equivalent(a, INDEX));
    if !evidence.is_empty() {
        return (EQUIVALENT, evidence, pending);
    }
    // The same rows, proved; the same order, not shown. One case's words all say which, since they
    // all read the frontend's one finding.
    let evidence = saying(INDEX, &|a| suite::evidence_rows(a, INDEX));
    if !evidence.is_empty() {
        return (EQUIVALENT_UNORDERED, evidence, pending);
    }
    let refuted = saying(GATHER, &|a| suite::refutes(a, GATHER));
    if !refuted.is_empty() {
        return (NOT_EQUIVALENT_GATHER, refuted, pending);
    }
    for (b, v) in [
        (GATHER, EQUIVALENT_GATHER),
        (GATHER_GENERATED, EQUIVALENT_GATHER_GENERATED),
        (GATHER_COMPUTED, EQUIVALENT_GATHER_COMPUTED),
    ] {
        let evidence = saying(b, &|a| suite::evidence_equivalent(a, b));
        if !evidence.is_empty() {
            return (v, evidence, pending);
        }
    }
    // The bounded search out of time alone leaves the case undecided rather than timed out: it
    // decides nothing, so more time for it could only ever find an alarm, which is no reason to
    // retry. cvc5 itself is a prover, and a prover cut off is a case cut off.
    let deciding = pending.iter().any(|a| a != "cvc5-bounded");
    (if deciding { TIMEOUT } else { UNDECIDED }, Vec::new(), pending)
}

/// The axes of an alarm on `case`, from what each axis in `axes` said of it: under one binding, one
/// claims equivalence and another refutes it. Read off the same answers as [`verdict`], so a run
/// without `--portfolio` sees exactly the alarms a portfolio would.
pub fn alarm(case: &Case, axes: &[&str]) -> Option<Vec<String>> {
    let (v, by, _) = verdict(&crate::check::pinned::observe(case, axes));
    (v == ALARM).then_some(by)
}

/// Everything a portfolio case needs besides the case itself.
pub struct Ctx<'a> {
    pub axes: &'a [&'static str],
    pub frontend: Option<&'a str>,
    pub prover: Option<&'a str>,
    pub ss: Option<&'a SsDriver>,
    /// `--sqleq-solver-timeout`: a cap within the deadline, when one was given.
    pub ss_cap_ms: Option<u64>,
    pub cvc5: Option<&'a Cvc5Driver>,
    /// `--cvc5-timeout`, likewise; it caps cvc5-bounded too.
    pub cvc5_cap_ms: Option<u64>,
    /// `--cvc5-bounded`: sqleq-cvc5 under `--bound`.
    pub cvc5_bounded: Option<&'a Cvc5Driver>,
    pub fuzz: Option<&'a str>,
    /// `--fuzz-seed`.
    pub fuzz_seed: u64,
    pub lean: Option<&'a str>,
    pub timeout: f64,
    pub smt_timeout_ms: Option<u64>,
    pub keep_dir: Option<&'a Path>,
    /// `--catalog`.
    pub catalog: Option<&'a str>,
    /// `--qed-mem-gib` and `--sqleq-solver-mem-gib`, in bytes.
    pub qed_mem: Option<u64>,
    pub ss_mem: Option<u64>,
    /// Whether the order of the two queries' rows is read: not under `--order ignore`
    /// ([`crate::check::case::lower`], [`fuzz::fuzz_args`]).
    pub ordered: bool,
}

/// Seconds left before `deadline`; all the time in the world when there is none (`-t inf`).
fn left(deadline: Option<Instant>) -> f64 {
    deadline.map_or(f64::INFINITY, |d| d.saturating_duration_since(Instant::now()).as_secs_f64())
}

enum SsAnswer {
    Row(Value),
    CutOff,
    Failed(String),
}

/// sqleq-solver on one packaged job, within what is left of the deadline. Its own cap is set a
/// margin short of the deadline, so it can write a `killed` row itself; the process-group kill at
/// the deadline is the backstop for a row that will not stop.
fn ss_one(
    driver: &SsDriver,
    name: &str,
    job: &Path,
    out: &Path,
    cap_ms: Option<u64>,
    mem: Option<u64>,
    deadline: Option<Instant>,
) -> SsAnswer {
    let remaining = left(deadline);
    let remaining_ms = (remaining * 1000.0) as u64;
    if remaining_ms == 0 {
        return SsAnswer::CutOff;
    }
    let margin = (remaining_ms / 10).clamp(50, 2000);
    let cap = remaining_ms.saturating_sub(2 * margin).max(1).min(cap_ms.unwrap_or(u64::MAX));
    let mut argv = driver.cmd.clone();
    argv.extend([
        job.to_string_lossy().into_owned(),
        out.to_string_lossy().into_owned(),
        format!("--timeout-ms={cap}"),
        format!("--grace-ms={margin}"),
    ]);
    let r = crate::check::proc::run_limited(&argv, Some(&driver.cwd), &[], Some(remaining), mem);
    if let Some(row) = solver::answered(out).remove(name) {
        return SsAnswer::Row(row);
    }
    if r.timed_out {
        return SsAnswer::CutOff;
    }
    let why = tail(&r.err);
    SsAnswer::Failed(if why.is_empty() { format!("sqleq-solver exit {}", r.rc) } else { why })
}

enum LeanAnswer {
    Record(Value),
    CutOff,
    Missing(String),
}

/// sqleq-lean on one pair, within what is left of the deadline: a pair file by its path, a corpus
/// row as a one-row CSV, whose record its corpus mode keys by the name of row 0. Its temporary
/// directory is put in the case's own, so a killed run leaves nothing behind.
fn lean_one(bin: &str, path: &str, row: Option<&CorpusRow>, workdir: &Path, deadline: Option<Instant>) -> LeanAnswer {
    let remaining = left(deadline);
    if remaining <= 0.0 {
        return LeanAnswer::CutOff;
    }
    let out = workdir.join("lean.json");
    let mut argv = vec![
        bin.to_string(),
        "--full-names".into(),
        "--json".into(),
        out.to_string_lossy().into_owned(),
        "--jobs".into(),
        "1".into(),
        "--timeout".into(),
        (remaining.ceil() as u64).max(1).to_string(),
    ];
    let key = match row {
        None => {
            argv.push(path.to_string());
            path.to_string()
        }
        // Not `row.csv`: the frontend writes and reads that one in this directory at the same time.
        Some(r) => match r.write_csv(workdir, "lean.row.csv") {
            Ok(csv) => {
                argv.extend(["--csv".into(), csv.to_string_lossy().into_owned()]);
                first_row_name()
            }
            Err(e) => return LeanAnswer::Missing(format!("cannot write the row: {e}")),
        },
    };
    let env = [("TMPDIR".to_string(), workdir.to_string_lossy().into_owned())];
    let r = crate::check::proc::run(&argv, None, &env, Some(remaining));
    if r.timed_out {
        return LeanAnswer::CutOff;
    }
    let got = std::fs::read_to_string(&out).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
    match got.as_ref().and_then(|g| g.get(&key)) {
        Some(rec) => LeanAnswer::Record(rec.clone()),
        None if got.is_some() => LeanAnswer::Missing("no record".into()),
        None => {
            let why = tail(&r.err);
            LeanAnswer::Missing(if why.is_empty() { "no output".into() } else { why })
        }
    }
}

/// One case through every backend in `ctx` at once.
pub fn run_case(item: &Item, ctx: &Ctx) -> Case {
    let t0 = Instant::now();
    let deadline = crate::check::proc::deadline_after(t0, ctx.timeout);
    let mut case = Case::of(item);
    let (src, name) = (item.path.as_path(), item.name.as_str());
    let wd = match Workdir::new(ctx.keep_dir, name) {
        Ok(w) => w,
        Err(e) => {
            case.message = format!("cannot create a work directory: {e}");
            case.portfolio = Some(Outcome { verdict: UNDECIDED.into(), ..Outcome::default() });
            return case;
        }
    };
    let workdir: PathBuf = wd.path.clone();
    let path = case.path.clone();
    let row = case.row.clone();
    let is_sql = case.has_pair();
    let dialect = case.dialect;
    // sqleq-lean reads the pair file itself, and reads it as PostgreSQL.
    let lean_reads = dialect.pick(ByDialect { postgres: true, mysql: false, sqlite: false });
    if ctx.lean.is_some() && is_sql && !lean_reads {
        lean::unsupported_dialect(&mut case);
    }
    let mut done: BTreeMap<String, f64> = BTreeMap::new();
    let since = |t0: Instant| t0.elapsed().as_secs_f64();

    let (fz, ln) = std::thread::scope(|s| {
        // The two axes that read the pair file themselves start at once, beside the frontend.
        let fz = ctx.fuzz.filter(|_| is_sql).map(|bin| {
            let (path, row, seed) = (&path, &row, ctx.fuzz_seed);
            s.spawn(move || {
                let remaining = left(deadline);
                let pair = match row {
                    Some(r) => fuzz::Pair::Row(r),
                    None => fuzz::Pair::File(path),
                };
                let r = if remaining > 0.0 {
                    fuzz::fuzz_one(bin, pair, remaining, seed, dialect, ctx.ordered)
                } else {
                    fuzz::Answer { word: "timeout".into(), note: String::new(), ms: 0, raw: None }
                };
                (r, since(t0))
            })
        });
        let ln = ctx.lean.filter(|_| is_sql && lean_reads).map(|bin| {
            let (path, row, workdir) = (&path, &row, &workdir);
            s.spawn(move || (lean_one(bin, path, row.as_ref(), workdir, deadline), since(t0)))
        });

        match ctx.frontend {
            None => case.status = LOWERED.into(),
            Some(fe) => {
                let json = if left(deadline) > 0.0 {
                    case::lower(&mut case, src, &workdir, fe, ctx.catalog, left(deadline), ctx.ordered)
                } else {
                    case.status = CASE_TIMEOUT.into();
                    case.message = "frontend timed out".into();
                    None
                };
                done.insert("frontend".into(), since(t0));
                if let Some(json) = json {
                    // The SQLSolver axis's job, packaged from the very plan the QED prover reads.
                    let ss = ctx.ss.and_then(|d| {
                        let job = workdir.join("ss.job.jsonl");
                        let out = workdir.join("ss.results.jsonl");
                        if left(deadline) > 0.0 {
                            case::package(&mut case, fe, &workdir, &json, &job, left(deadline));
                        } else {
                            case.s_bucket = Some(solver::TIMEOUT.into());
                            case.s_note = "still running at the deadline".into();
                        }
                        case.s_bucket.is_none().then(|| {
                            let name = name.to_string();
                            s.spawn(move || (ss_one(d, &name, &job, &out, ctx.ss_cap_ms, ctx.ss_mem, deadline), since(t0)))
                        })
                    });
                    // The cvc5 axes' job: the plan under the case's name, in the case's directory,
                    // one for both, each writing its row to a file of its own.
                    let job = workdir.join("cvc5.job.jsonl");
                    let drivers: Vec<&Cvc5Driver> = [ctx.cvc5, ctx.cvc5_bounded].into_iter().flatten().collect();
                    if !drivers.is_empty() {
                        if let Err(e) = cvc5::write_job(name, &workdir.join(&json), &job) {
                            for d in &drivers {
                                let slot = case.cvc5_slot(d.bound.is_some());
                                *slot.bucket = Some(cvc5::ERROR.into());
                                *slot.note = format!("could not write the cvc5 job: {e}");
                            }
                        }
                    }
                    let cv: Vec<_> = drivers
                        .into_iter()
                        .filter(|d| case.cvc5_bucket(d.bound.is_some()).is_none())
                        .map(|d| {
                            let (name, job) = (name.to_string(), job.clone());
                            let out = cvc5::results_path(&workdir, &name, d);
                            (d, s.spawn(move || (cvc5::cvc5_one(d, &name, &job, &out, ctx.cvc5_cap_ms, left(deadline)), since(t0))))
                        })
                        .collect();
                    match ctx.prover {
                        Some(p) => {
                            if left(deadline) > 0.0 {
                                case::prove(&mut case, &workdir, &json, p, left(deadline), ctx.smt_timeout_ms, ctx.qed_mem);
                            } else {
                                case.status = CASE_TIMEOUT.into();
                                case.message = "prover timed out".into();
                            }
                            done.insert("qed".into(), since(t0));
                        }
                        None => case.status = LOWERED.into(),
                    }
                    for (d, h) in cv {
                        if let Ok((answer, t)) = h.join() {
                            cvc5::settle(&mut case, answer, d);
                            done.insert(if d.bound.is_some() { "cvc5-bounded" } else { "cvc5" }.into(), t);
                        }
                    }
                    if let Some(h) = ss {
                        if let Ok((answer, t)) = h.join() {
                            match answer {
                                SsAnswer::Row(row) => solver::attach(&mut case, &row),
                                SsAnswer::CutOff => {
                                    case.s_bucket = Some(solver::TIMEOUT.into());
                                    case.s_note = "still running at the deadline".into();
                                }
                                SsAnswer::Failed(why) => {
                                    case.s_bucket = Some(solver::ERROR.into());
                                    case.s_note = why;
                                }
                            }
                            done.insert("sqleq-solver".into(), t);
                        }
                    }
                }
            }
        }
        (fz.and_then(|h| h.join().ok()), ln.and_then(|h| h.join().ok()))
    });

    if let Some((answer, t)) = fz {
        answer.attach(&mut case);
        done.insert("fuzz".into(), t);
    }
    if let Some((answer, t)) = ln {
        match answer {
            LeanAnswer::Record(rec) => lean::attach(&mut case, &rec),
            LeanAnswer::CutOff => case.l_verdict = Some("timeout".into()),
            LeanAnswer::Missing(why) => (case.l_verdict, case.l_reason) = (Some("missing".into()), why),
        }
        done.insert("lean".into(), t);
    }
    case.wall = since(t0);
    case.portfolio = Some(outcome(&case, ctx.axes, done));
    case
}

fn outcome(case: &Case, axes: &[&str], done: BTreeMap<String, f64>) -> Outcome {
    let (v, mut by, pending) = verdict(&crate::check::pinned::observe(case, axes));
    let at = |a: &String| done.get(a).copied().unwrap_or(f64::INFINITY);
    by.sort_by(|a, b| at(a).total_cmp(&at(b)));
    let first_s = by.first().and_then(|a| done.get(a).copied());
    Outcome { verdict: v.into(), by, pending, done, first_s, retried: false }
}

/// Whether a case the parallel pass left undecided is worth one serial re-run: it ran out of time,
/// or a backend failed in a way that load can cause. A refusal is deterministic and never is.
pub fn worth_retrying(case: &Case) -> bool {
    let Some(o) = &case.portfolio else { return false };
    match o.verdict.as_str() {
        TIMEOUT => true,
        UNDECIDED => {
            case.status == PANIC
                || case.status == ERROR
                || matches!(case.s_bucket.as_deref(), Some(solver::ERROR) | Some(solver::MISSING))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(pairs: &[(&str, &str)]) -> (&'static str, Vec<String>, Vec<String>) {
        let observed = pairs.iter().map(|(a, w)| (a.to_string(), (w.to_string(), String::new()))).collect();
        verdict(&observed)
    }

    /// (label, axis -> word, expected verdict)
    type Row<'a> = (&'a str, Vec<(&'a str, &'a str)>, &'a str);

    #[test]
    fn verdict_rows() {
        let rows: Vec<Row> = vec![
            ("a proof", vec![("frontend", "emit"), ("qed", "proved"), ("fuzz", "no-counterexample")], EQUIVALENT),
            ("the second prover's proof", vec![("qed", "no-proof"), ("sqleq-solver", "proved")], EQUIVALENT),
            ("reflexive is still a proof", vec![("frontend", "emit-reflexive"), ("qed", "proved-literal")], EQUIVALENT),
            // Settled by reflexivity although the frontend refused it: no plan, and no prover needed.
            ("refused, but reflexive", vec![("frontend", "reflexive"), ("qed", "no-plan"), ("fuzz", "no-counterexample")], EQUIVALENT),
            ("reflexive and a counterexample", vec![("frontend", "reflexive"), ("fuzz", "counterexample")], ALARM),
            // Identical IR settles the pair even when the prover fails on it.
            ("lowered alike, prover timed out", vec![("frontend", "emit-reflexive"), ("qed", "timeout")], EQUIVALENT),
            ("a plain refusal decides nothing", vec![("frontend", "refuse:unsupported"), ("qed", "no-plan")], UNDECIDED),
            ("a counterexample", vec![("qed", "no-proof"), ("fuzz", "counterexample")], NOT_EQUIVALENT),
            ("a proof and a counterexample", vec![("qed", "proved"), ("fuzz", "counterexample")], ALARM),
            ("a literal proof and a counterexample", vec![("sqleq-solver", "proved-literal"), ("fuzz", "counterexample")], ALARM),
            // Different bindings: the Lean proof relates the parameters by the gather rule.
            ("lean and fuzz", vec![("lean", "proved-gather"), ("fuzz", "counterexample")], NOT_EQUIVALENT),
            ("lean alone", vec![("frontend", "refuse:parameter-misaligned"), ("lean", "proved-gather")], EQUIVALENT_GATHER),
            ("lean generated", vec![("lean", "proved-gather-generated")], EQUIVALENT_GATHER_GENERATED),
            ("lean computed", vec![("lean", "proved-gather-computed")], EQUIVALENT_GATHER_COMPUTED),
            ("lean computed, no witness", vec![("lean", "no-witness-computed")], UNDECIDED),
            // The same binding: a gather counterexample contradicts a Lean proof, vacuous or not.
            ("lean and a gather counterexample", vec![("lean", "proved-gather"), ("fuzz", "counterexample-gather")], ALARM),
            ("lean no-witness and a gather counterexample", vec![("lean", "no-witness"), ("fuzz", "counterexample-gather")], ALARM),
            ("a gather counterexample", vec![("lean", "unsupported"), ("fuzz", "counterexample-gather")], NOT_EQUIVALENT_GATHER),
            ("no gather counterexample", vec![("lean", "unsupported"), ("fuzz", "no-counterexample-gather")], UNDECIDED),
            // Index binding is read first, and a proof under it is not contradicted by the gather rule.
            ("an index proof and a gather counterexample", vec![("qed", "proved"), ("fuzz", "counterexample-gather")], EQUIVALENT),
            // A plan the frontend lowers under the gather rule: what the frontend and the provers
            // say of it is a cross-check of the family. It decides nothing of a pair, alone or
            // together...
            (
                "the provers' gather proofs",
                vec![("frontend", "emit-gather"), ("sqleq-solver", "proved-gather"), ("cvc5", "proved-gather"), ("fuzz", "no-counterexample-gather")],
                UNDECIDED,
            ),
            (
                "one plan twice under the rule",
                vec![("frontend", "emit-reflexive-gather"), ("sqleq-solver", "proved-literal-gather"), ("cvc5", "proved-literal-gather")],
                UNDECIDED,
            ),
            ("a gather proof beside Lean's vacuous one", vec![("lean", "no-witness"), ("sqleq-solver", "proved-gather")], UNDECIDED),
            ("a gather proof and Lean cut off", vec![("sqleq-solver", "proved-gather"), ("lean", "timeout")], TIMEOUT),
            // ...and is a claim all the same: against a counterexample under the rule, and against
            // a model of the plan, it is an alarm.
            ("a gather proof and a gather counterexample", vec![("sqleq-solver", "proved-gather"), ("fuzz", "counterexample-gather")], ALARM),
            ("a cvc5 gather proof and a gather counterexample", vec![("cvc5", "proved-literal-gather"), ("fuzz", "counterexample-gather")], ALARM),
            (
                "one plan twice under the rule and a gather counterexample",
                vec![("frontend", "emit-reflexive-gather"), ("fuzz", "counterexample-gather")],
                ALARM,
            ),
            (
                "a bounded literal gather proof and a gather counterexample",
                vec![("cvc5-bounded", "proved-literal-gather"), ("fuzz", "counterexample-gather")],
                ALARM,
            ),
            ("a gather proof and a cvc5 model", vec![("sqleq-solver", "proved-gather"), ("cvc5", "model")], ALARM),
            ("a cvc5 gather proof and a bounded model", vec![("cvc5", "proved-gather"), ("cvc5-bounded", "model")], ALARM),
            ("one plan twice under the rule and a model", vec![("frontend", "emit-reflexive-gather"), ("cvc5-bounded", "model")], ALARM),
            // A model of such a plan alone is a model: it decides nothing.
            ("a cvc5 model of a plan under the rule", vec![("frontend", "emit-gather"), ("cvc5", "model"), ("lean", "unsupported")], UNDECIDED),
            // A counterexample with `$N` bound alike is of another relation than the proof.
            ("a gather proof and an index counterexample", vec![("sqleq-solver", "proved-gather"), ("fuzz", "counterexample")], NOT_EQUIVALENT),
            // Beside Lean's proof the verdict is Lean's, as it is without them.
            (
                "lean and the provers under the rule",
                vec![("lean", "proved-gather"), ("frontend", "emit-reflexive-gather"), ("sqleq-solver", "proved-literal-gather"), ("cvc5", "proved-gather")],
                EQUIVALENT_GATHER,
            ),
            // Possibly vacuous: a claim, not evidence.
            ("lean no-witness", vec![("lean", "no-witness"), ("fuzz", "no-counterexample")], UNDECIDED),
            ("nothing decisive, all done", vec![("qed", "no-proof"), ("fuzz", "no-counterexample")], UNDECIDED),
            ("nothing decisive, one cut off", vec![("qed", "timeout"), ("fuzz", "no-counterexample")], TIMEOUT),
            ("the frontend cut off", vec![("frontend", "timeout"), ("qed", "no-plan"), ("fuzz", "no-counterexample")], TIMEOUT),
            ("a refusal", vec![("frontend", "refuse:unsupported"), ("qed", "no-plan"), ("fuzz", "error")], UNDECIDED),
            ("a proof beats a cut-off", vec![("qed", "proved"), ("sqleq-solver", "timeout")], EQUIVALENT),
            // cvc5's model refutes under the plan's reading only: alone it decides nothing (the
            // database may be one the DDL forbids), against a proof over the same plan it is an
            // alarm. Its proof is a prover's proof (`suite::evidence_equivalent`): alone it
            // decides the case, and against a refutation it is an alarm. Under set semantics its
            // answers are about an approximation, and neither claim nor refute.
            ("a cvc5 model", vec![("qed", "no-proof"), ("cvc5", "model"), ("fuzz", "no-counterexample")], UNDECIDED),
            ("a cvc5 proof", vec![("sqleq-solver", "no-proof"), ("cvc5", "proved"), ("fuzz", "no-counterexample")], EQUIVALENT),
            ("a cvc5 proof of two plans that are one", vec![("frontend", "emit-reflexive"), ("cvc5", "proved-literal")], EQUIVALENT),
            ("a cvc5 proof beats a cut-off", vec![("cvc5", "proved"), ("sqleq-solver", "timeout")], EQUIVALENT),
            ("a proof and a cvc5 model", vec![("qed", "proved"), ("cvc5", "model")], ALARM),
            ("a cvc5 proof and a counterexample", vec![("cvc5", "proved"), ("fuzz", "counterexample")], ALARM),
            ("a cvc5 proof under sets", vec![("qed", "no-proof"), ("cvc5", "proved-sets"), ("fuzz", "no-counterexample")], UNDECIDED),
            ("a cvc5 proof under sets and a counterexample", vec![("cvc5", "proved-sets"), ("fuzz", "counterexample")], NOT_EQUIVALENT),
            ("a proof and a cvc5 model under sets", vec![("qed", "proved"), ("cvc5", "model-sets")], EQUIVALENT),
            ("cvc5 undecided", vec![("qed", "no-proof"), ("cvc5", "no-proof"), ("fuzz", "no-counterexample")], UNDECIDED),
            // cvc5 is a prover: cut off, it leaves the case timed out like any other.
            ("cvc5 timed out", vec![("sqleq-solver", "no-proof"), ("cvc5", "timeout"), ("fuzz", "no-counterexample")], TIMEOUT),
            ("qed timed out beside cvc5", vec![("qed", "timeout"), ("cvc5", "timeout"), ("fuzz", "no-counterexample")], TIMEOUT),
            // cvc5-bounded's model is cvc5's: an alarm against a proof, nothing alone. Its
            // `no-model` claims nothing, and its timeout alone is no reason to call the case timed
            // out, and retry it: the search decides nothing.
            ("a bounded model", vec![("qed", "no-proof"), ("cvc5-bounded", "model"), ("fuzz", "no-counterexample")], UNDECIDED),
            ("a proof and a bounded model", vec![("sqleq-solver", "proved"), ("cvc5-bounded", "model")], ALARM),
            ("a cvc5 proof and a bounded model", vec![("cvc5", "proved"), ("cvc5-bounded", "model")], ALARM),
            ("no bounded model", vec![("qed", "no-proof"), ("cvc5-bounded", "no-model"), ("fuzz", "no-counterexample")], UNDECIDED),
            ("no bounded model and a counterexample", vec![("cvc5-bounded", "no-model"), ("fuzz", "counterexample")], NOT_EQUIVALENT),
            ("a bounded literal proof", vec![("cvc5-bounded", "proved-literal"), ("fuzz", "counterexample")], ALARM),
            ("cvc5-bounded timed out", vec![("qed", "no-proof"), ("cvc5-bounded", "timeout"), ("cvc5", "no-proof")], UNDECIDED),
            ("cvc5-bounded timed out beside cvc5", vec![("cvc5-bounded", "timeout"), ("cvc5", "timeout")], TIMEOUT),
            ("a bounded literal proof alone", vec![("cvc5-bounded", "proved-literal"), ("fuzz", "no-counterexample")], UNDECIDED),
        ];
        for (label, observed, want) in rows {
            assert_eq!(v(&observed).0, want, "{label}");
        }
    }

    /// A pair one of whose queries ends in an `ORDER BY` the frontend does not show the same on
    /// both sides (#474): its proofs are of the rows.
    #[test]
    fn verdict_rows_of_a_pair_whose_order_is_not_shown_the_same() {
        let rows: Vec<Row> = vec![
            (
                "a proof of the rows",
                vec![("frontend", "emit"), ("sqleq-solver", "proved-unordered"), ("fuzz", "no-counterexample-unordered")],
                EQUIVALENT_UNORDERED,
            ),
            ("the second prover's", vec![("qed", "no-proof"), ("sqleq-solver", "proved-unordered")], EQUIVALENT_UNORDERED),
            (
                "two plans that are one",
                vec![("frontend", "emit-reflexive-unordered"), ("qed", "proved-literal-unordered")],
                EQUIVALENT_UNORDERED,
            ),
            (
                "refused, and one query but for its order",
                vec![("frontend", "reflexive-unordered"), ("qed", "no-plan"), ("fuzz", "no-counterexample-unordered")],
                EQUIVALENT_UNORDERED,
            ),
            ("lowered alike, prover timed out", vec![("frontend", "emit-reflexive-unordered"), ("qed", "timeout")], EQUIVALENT_UNORDERED),
            // The rows are still claimed, so a counterexample in them is still an alarm.
            ("a proof of the rows and a counterexample", vec![("qed", "proved-unordered"), ("fuzz", "counterexample")], ALARM),
            (
                "a literal proof of the rows and a counterexample",
                vec![("sqleq-solver", "proved-literal-unordered"), ("fuzz", "counterexample")],
                ALARM,
            ),
            ("one query but for its order, and a counterexample", vec![("frontend", "reflexive-unordered"), ("fuzz", "counterexample")], ALARM),
            ("a proof of the rows and a cvc5 model", vec![("sqleq-solver", "proved-unordered"), ("cvc5", "model")], ALARM),
            ("a cvc5 proof of the rows and a counterexample", vec![("cvc5", "proved-unordered"), ("fuzz", "counterexample")], ALARM),
            (
                "a bounded literal proof of the rows and a counterexample",
                vec![("cvc5-bounded", "proved-literal-unordered"), ("fuzz", "counterexample")],
                ALARM,
            ),
            // cvc5's proof of the rows decides as the other provers' does; the fuzz's word is no
            // evidence.
            (
                "a cvc5 proof of the rows",
                vec![("sqleq-solver", "no-proof"), ("cvc5", "proved-unordered"), ("fuzz", "no-counterexample-unordered")],
                EQUIVALENT_UNORDERED,
            ),
            ("no counterexample in the rows", vec![("qed", "no-proof"), ("fuzz", "no-counterexample-unordered")], UNDECIDED),
            ("nothing decisive, one cut off", vec![("qed", "timeout"), ("fuzz", "no-counterexample-unordered")], TIMEOUT),
            ("a proof of the rows beats a cut-off", vec![("qed", "proved-unordered"), ("sqleq-solver", "timeout")], EQUIVALENT_UNORDERED),
            // The same rows as two lists, on an instance: the difference a proof of the rows
            // leaves open, and no contradiction of it.
            (
                "a proof of the rows and a counterexample in the order",
                vec![("sqleq-solver", "proved-unordered"), ("fuzz", "counterexample-order")],
                NOT_EQUIVALENT,
            ),
            (
                "one query but for its order, and a counterexample in the order",
                vec![("frontend", "reflexive-unordered"), ("fuzz", "counterexample-order")],
                NOT_EQUIVALENT,
            ),
            ("a counterexample in the order alone", vec![("qed", "no-proof"), ("fuzz", "counterexample-order")], NOT_EQUIVALENT),
            ("and a prover cut off", vec![("qed", "timeout"), ("fuzz", "counterexample-order")], NOT_EQUIVALENT),
            // Against a proof of the order it is a contradiction: the frontend showed the two
            // orders the same, or a prover's word was not given its `-unordered`.
            ("a plain proof and a counterexample in the order", vec![("qed", "proved"), ("fuzz", "counterexample-order")], ALARM),
            (
                "a literal proof and a counterexample in the order",
                vec![("sqleq-solver", "proved-literal"), ("fuzz", "counterexample-order")],
                ALARM,
            ),
            ("one query and a counterexample in the order", vec![("frontend", "reflexive"), ("fuzz", "counterexample-order")], ALARM),
            ("a cvc5 proof and a counterexample in the order", vec![("cvc5", "proved"), ("fuzz", "counterexample-order")], ALARM),
            // A cvc5 model is of the rows, and a counterexample in the order says the rows agreed
            // on its instance: the two are about two things.
            ("a cvc5 model and a counterexample in the order", vec![("cvc5", "model"), ("fuzz", "counterexample-order")], NOT_EQUIVALENT),
        ];
        for (label, observed, want) in rows {
            assert_eq!(v(&observed).0, want, "{label}");
        }
        // Decisive: the rows are settled, and more time would not show the order.
        assert!(decisive(EQUIVALENT_UNORDERED));
        assert!(ORDER.contains(&EQUIVALENT_UNORDERED));
        // A counterexample in the order rests on the fuzzer alone, and an alarm on it names both.
        assert_eq!(v(&[("sqleq-solver", "proved-unordered"), ("fuzz", "counterexample-order")]).1, ["fuzz"]);
        assert_eq!(v(&[("sqleq-solver", "proved"), ("fuzz", "counterexample-order")]).1, ["fuzz", "sqleq-solver"]);
    }

    /// The provers' words for a plan lowered under the gather rule are no part of what a verdict
    /// rests on, and are named in an alarm they are half of.
    #[test]
    fn a_gather_verdict_rests_on_lean_alone() {
        let all = [
            ("lean", "proved-gather"),
            ("frontend", "emit-reflexive-gather"),
            ("sqleq-solver", "proved-literal-gather"),
            ("cvc5", "proved-literal-gather"),
        ];
        assert_eq!(v(&all), (EQUIVALENT_GATHER, vec!["lean".to_string()], Vec::new()));
        let alarm = v(&[("sqleq-solver", "proved-gather"), ("cvc5", "proved-gather"), ("fuzz", "counterexample-gather")]);
        assert_eq!(alarm, (ALARM, vec!["fuzz".to_string(), "sqleq-solver".to_string(), "cvc5".to_string()], Vec::new()));
        // No word of theirs is evidence under any binding, and each is a claim under the three
        // the gather rule has.
        for axis in ["frontend", "sqleq-solver", "cvc5", "cvc5-bounded"] {
            for b in suite::BINDINGS.iter().chain([&suite::IR]) {
                for w in suite::evidence_equivalent(axis, b).iter().chain(suite::evidence_rows(axis, b)) {
                    assert!(!w.ends_with("-gather"), "{axis} under {b}: {w} is evidence");
                }
            }
            for b in suite::GATHERS {
                assert!(suite::claims_rows(axis, b).iter().all(|w| w.ends_with("-gather")), "{axis} under {b}");
                assert!(!suite::claims_rows(axis, b).is_empty(), "{axis} claims nothing under {b}");
            }
            assert!(suite::claims_rows(axis, INDEX).iter().all(|w| !w.ends_with("-gather")), "{axis} under index");
        }
        // The QED prover is not asked about such a plan, and has no word for one.
        assert!(suite::words("qed").iter().all(|w| !w.ends_with("-gather")));
        assert!(!suite::axis_bindings("qed").contains(&GATHER));
    }

    #[test]
    fn verdicts_say_what_they_rest_on_and_what_was_cut_off() {
        assert_eq!(
            v(&[("qed", "proved"), ("sqleq-solver", "proved"), ("fuzz", "timeout")]),
            (EQUIVALENT, vec!["qed".to_string(), "sqleq-solver".to_string()], vec!["fuzz".to_string()])
        );
        assert_eq!(
            v(&[("qed", "proved"), ("sqleq-solver", "no-proof"), ("fuzz", "counterexample")]).1,
            ["fuzz", "qed"],
            "an alarm names both sides"
        );
        // A verdict that rests on cvc5 says so: alone, and beside another prover.
        assert_eq!(
            v(&[("sqleq-solver", "no-proof"), ("cvc5", "proved"), ("cvc5-bounded", "timeout")]),
            (EQUIVALENT, vec!["cvc5".to_string()], vec!["cvc5-bounded".to_string()])
        );
        assert_eq!(v(&[("sqleq-solver", "proved"), ("cvc5", "proved")]).1, ["sqleq-solver", "cvc5"]);
    }

    #[test]
    fn every_verdict_is_ordered_and_decisive_ones_are_marked() {
        assert!(ORDER.iter().all(|o| decisive(o) == !matches!(*o, TIMEOUT | UNDECIDED)));
    }
}
