// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The cvc5 axis.
//!
//! `sqleq-cvc5` encodes the lowered `Input` -- the same plan sqleq-solver reads
//! -- as an SMT problem over cvc5's theory of bags (or sets) of tuples, after the LPAR'24 relations
//! work's Java translator, and asks cvc5 for a model. `unsat` is a proof under that encoding; `sat`
//! comes with the model's tables, a database on which the two encodings differ. `docs/CVC5.md`
//! says what the encoding reads literally and what it approximates.
//!
//! Unlike the SQLSolver axes, this one can refute, and unlike the fuzz axis its refutation is not
//! an executed counterexample: it is a database under the encoding's readings of the types, which
//! the driver checked against the assertions (by the value cvc5 gives each), and under the plan's constraints
//! alone -- the frontend drops those it cannot carry, so the database may be one the DDL forbids.
//! The bucket is therefore `model`, a word of its own, so that a reader never confuses it with
//! sqleq-fuzz's `counterexample`; the suite reads it as a refutation under the plan's own binding
//! (`suite::IR`), where every prover's proof also claims: a model and a proof over one plan are an
//! alarm, and a model alone decides no verdict.
//!
//! The **cvc5-bounded** axis asks the same driver under `--bound=N` (`--cvc5-bounded`): every
//! table holds at most `k` rows, for `k` from 0 to `N`, and the first `sat`, if exact, is its
//! `model`, a database that small -- under the encoding's readings, like the cvc5 axis's model,
//! and so the same refutation of the plan. `unsat` up to `N` is `no-model`, which is no proof: a
//! pair may differ only on a bigger database. It is a model finder beside the prover, as sqleq-fuzz
//! is beside sqleq-solver, but over bags of symbolic rows rather than executed trials.
//!
//! The driver is cheap to start and ends a row itself a moment after its time limit, so the axis
//! runs one process per case, in parallel like sqleq-fuzz, with the case's deadline as the
//! backstop: cvc5 often does not notice its limit (#514), and a process can be ended where a
//! thread cannot. The job is the plan itself under the case's name (`write_job`), packaged while
//! the case's working directory still exists.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use serde::Serialize;
use serde_json::Value;

use crate::check::case::{ss_slug, Case};
use crate::check::discover::Cvc5Driver;
use crate::check::util::tail;

pub const PROVED: &str = "proved";
pub const PROVED_LITERAL: &str = "proved-literal";
/// `proved` and `proved-literal`, of a pair whose two final orderings the frontend does not show
/// the same ([`Case::unordered`]): the encoding compares two bags, so each is a proof of the rows
/// and says nothing of their order (#474).
pub const PROVED_UNORDERED: &str = "proved-unordered";
pub const PROVED_LITERAL_UNORDERED: &str = "proved-literal-unordered";
/// `proved` and `proved-literal`, of a plan lowered under the gather rule ([`Case::gathered`]):
/// each is a proof of the pair that rule binds, in which the `unnest` side's arrays are the
/// `VALUES` side's rows, and is evidence for no pair.
pub const PROVED_GATHER: &str = "proved-gather";
pub const PROVED_LITERAL_GATHER: &str = "proved-literal-gather";
/// cvc5 found a database on which its encodings of the two queries differ.
pub const MODEL: &str = "model";
/// `unknown`, a model that is only a candidate, or a pair whose two queries return rows of
/// different sorts, which the encoding cannot compare.
pub const NO_PROOF: &str = "no-proof";
/// The plan was not encoded: a construct with no faithful term, or no plan at all.
pub const UNSUPPORTED: &str = "unsupported";
/// `EQ` under `--cvc5-semantics sets`: the two encodings agree once duplicates collapse, which says
/// nothing about the pair under SQL's bags (`UNION ALL` and `UNION` are one set), so it is no proof
/// and claims nothing.
pub const PROVED_SETS: &str = "proved-sets";
/// A model under `--cvc5-semantics sets`: a database on which the two set approximations differ,
/// which the bag encodings need not, so it refutes nothing.
pub const MODEL_SETS: &str = "model-sets";
pub const TIMEOUT: &str = "timeout";
pub const ERROR: &str = "error";
/// Never answered.
pub const MISSING: &str = "missing";
pub const ORDER: [&str; 14] = [
    PROVED,
    PROVED_LITERAL,
    PROVED_UNORDERED,
    PROVED_LITERAL_UNORDERED,
    PROVED_GATHER,
    PROVED_LITERAL_GATHER,
    MODEL,
    PROVED_SETS,
    MODEL_SETS,
    NO_PROOF,
    UNSUPPORTED,
    TIMEOUT,
    ERROR,
    MISSING,
];

/// `bucket` as it is said of a pair whose order the frontend does not show the same: a proof
/// becomes a proof of the rows, and every other bucket is what it was. `proved-sets` claims
/// nothing to begin with.
fn unordered(bucket: &'static str) -> &'static str {
    match bucket {
        PROVED => PROVED_UNORDERED,
        PROVED_LITERAL => PROVED_LITERAL_UNORDERED,
        other => other,
    }
}

/// `bucket` as it is said of a plan lowered under the gather rule: a proof becomes a proof of the
/// pair that rule binds, and every other bucket is what it was. A `model` is of the plan as it
/// stands, as every model is.
fn gathered(bucket: &'static str) -> &'static str {
    match bucket {
        PROVED => PROVED_GATHER,
        PROVED_LITERAL => PROVED_LITERAL_GATHER,
        other => other,
    }
}
/// cvc5-bounded: no database with at most the bound's rows in each table tells the two encodings
/// apart. Not a proof.
pub const NO_MODEL: &str = "no-model";
/// cvc5-bounded: `unknown` before the bound was reached, a candidate model -- one under
/// uninterpreted symbols, of a plan that lacks a constraint its rows may break or says it lacks
/// something of the statements, or of a plan with an assumption nothing proved -- or rows the
/// encoding cannot compare.
pub const UNKNOWN: &str = "unknown";
/// The most rows a table holds under cvc5-bounded unless `--cvc5-bound` says otherwise. Under
/// `--expect pinned` a pair's `cvc5-bound:` line says it instead: a `no-model` is only true of one
/// bound.
pub const DEFAULT_BOUND: u32 = 3;
pub const BOUNDED_ORDER: [&str; 10] = [
    PROVED_LITERAL,
    PROVED_LITERAL_UNORDERED,
    PROVED_LITERAL_GATHER,
    MODEL,
    NO_MODEL,
    UNKNOWN,
    UNSUPPORTED,
    TIMEOUT,
    ERROR,
    MISSING,
];

/// The note of a model of a plan that carries the pair's sort keys ([`Case::keyed`]): the two
/// queries of the plan differ on it, and the pair's may not. It is a `model` all the same, a
/// refutation of the plan under the plan's own reading, which a proof of that plan contradicts.
fn keyed_model(rows: &Option<String>) -> String {
    format!("of the plan with the sort keys as columns, where a key alone may differ: {}", rows.as_deref().unwrap_or_default())
}

/// The note of a model the driver does not call exact: its reason (`model_inexact`; a driver
/// older than that field had one reason only), then the rows.
fn candidate(why: &Option<String>, rows: &Option<String>) -> String {
    format!(
        "candidate model, {}: {}",
        why.as_deref().unwrap_or("under uninterpreted symbols"),
        rows.as_deref().unwrap_or_default()
    )
}

/// The driver's raw verdicts, bucketed. `NEQ` is a `model` only with an exact model: one found
/// with no uninterpreted symbol in the problem, so that it is a database and nothing more, one
/// whose rows break no constraint the plan says it lacks (#462), and one of a plan that names
/// nothing it lacks of the statements. A model under an uninterpreted function also fixes that
/// function's values, which the real one may not take; a model of a table whose `CHECK` did not
/// reach the plan may hold a row the engine refuses; two `INSERT`s under `ON CONFLICT` may leave one
/// table from the two lists of rows a model tells apart. Each is a candidate rather than a claim; and an `NEQ`
/// with no model says the two queries' rows have different sorts, which the IR's guard types can
/// make of two queries that agree on every database. All are `no-proof`, with the reason in the
/// note.
fn bucket_of(rec: &Value) -> &'static str {
    let exact = rec.get("model_exact").is_none_or(crate::check::util::truthy);
    match rec.get("verdict").and_then(Value::as_str).unwrap_or("") {
        "EQ" => PROVED,
        "NEQ" if rec.get("model").is_some() && exact => MODEL,
        "NEQ" | "UNKNOWN" => NO_PROOF,
        "NOTRANS" | "NOIR" => UNSUPPORTED,
        "TIMEOUT" | "HANG" => TIMEOUT,
        _ => ERROR,
    }
}

/// The rows a driver wrote, by name; a torn last line is dropped.
pub fn answered(path: &Path) -> std::collections::HashMap<String, Value> {
    let mut out = std::collections::HashMap::new();
    let Ok(text) = std::fs::read_to_string(path) else { return out };
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Ok(rec) = serde_json::from_str::<Value>(line) {
            if let Some(name) = rec.get("name").and_then(Value::as_str) {
                out.insert(name.to_string(), rec);
            }
        }
    }
    out
}

/// A cvc5-bounded row's bucket: `BOUNDED` is `no-model`, and `EQ` only a literal proof, the two
/// plans being one; any other `EQ` is a driver that did not bound the tables, an error.
fn bounded_bucket_of(rec: &Value) -> &'static str {
    let exact = rec.get("model_exact").is_none_or(crate::check::util::truthy);
    let literal = rec.get("literal").is_some_and(crate::check::util::truthy);
    match rec.get("verdict").and_then(Value::as_str).unwrap_or("") {
        "EQ" if literal => PROVED_LITERAL,
        "NEQ" if rec.get("model").is_some() && exact => MODEL,
        "BOUNDED" => NO_MODEL,
        "NEQ" | "UNKNOWN" => UNKNOWN,
        "NOTRANS" | "NOIR" => UNSUPPORTED,
        "TIMEOUT" | "HANG" => TIMEOUT,
        _ => ERROR,
    }
}

/// One cvc5-bounded row, bucketed onto its case.
pub fn attach_bounded(case: &mut Case, rec: &Value) {
    let rows_only = case.unordered();
    let keyed = case.keyed();
    let bound_under = case.binding;
    let slot = case.cvc5_slot(true);
    *slot.raw = Some(rec.clone());
    *slot.verdict = rec.get("verdict").and_then(Value::as_str).map(str::to_string);
    *slot.ms = rec.get("ms").cloned();
    let mut bucket = bounded_bucket_of(rec);
    if rec.get("killed").is_some_and(crate::check::util::truthy) && !matches!(bucket, PROVED_LITERAL | MODEL | NO_MODEL) {
        bucket = TIMEOUT;
    }
    let text = |k: &str| rec.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    let bound = rec.get("bound").and_then(Value::as_u64);
    let rows = |n: u64| if n == 1 { "1 row".to_string() } else { format!("{n} rows") };
    *slot.note = match bucket {
        MODEL if keyed => keyed_model(&text("counterexample")),
        MODEL => text("counterexample").unwrap_or_default(),
        NO_MODEL => format!("none with at most {} a table", rows(bound.unwrap_or(0))),
        UNKNOWN if rec.get("model").is_some() => {
            candidate(&text("model_inexact"), &text("counterexample"))
        }
        UNKNOWN | TIMEOUT => {
            let why = text("incomparable").or_else(|| text("unknown")).unwrap_or_default();
            match bound.filter(|n| *n > 0) {
                Some(n) => format!("{why}, after none with at most {} a table", rows(n)).trim_start_matches(", ").to_string(),
                None => why,
            }
        }
        UNSUPPORTED => text("refused").unwrap_or_default(),
        PROVED_LITERAL => String::new(),
        _ if rec.get("verdict").and_then(Value::as_str) == Some("EQ") => "the driver proved: it was not run with --bound".into(),
        _ => text("error").or_else(|| text("refused")).map(|s| tail(&s)).unwrap_or_default(),
    };
    // A claim is this case's only where the driver says it read the plan's binding.
    if let Some(why) = super::other_binding(rec, bound_under).filter(|_| matches!(bucket, PROVED_LITERAL | MODEL)) {
        *slot.bucket = Some(ERROR.into());
        *slot.note = why;
        return;
    }
    if bound_under == crate::ir::Binding::Gather {
        bucket = gathered(bucket);
    } else if rows_only {
        bucket = unordered(bucket);
    }
    *slot.bucket = Some(bucket.to_string());
}

/// One answered row, bucketed onto its case, the driver having been asked to encode under set
/// semantics (`sets`) or bags. The semantics is the harness's own, not the row's: a row that says it
/// was encoded under the other is a driver fault, an `error`.
pub fn attach(case: &mut Case, rec: &Value, sets: bool) {
    case.c_raw = Some(rec.clone());
    case.c_verdict = rec.get("verdict").and_then(Value::as_str).map(str::to_string);
    case.c_ms = rec.get("ms").cloned();
    let mut bucket = bucket_of(rec);
    let flag = |k: &str| rec.get(k).is_some_and(crate::check::util::truthy);
    if bucket == PROVED && flag("literal") {
        bucket = PROVED_LITERAL;
    }
    // Under set semantics an answer is about the approximation, not the pair: its own words, which
    // the suite reads neither as a claim nor as a refutation. A literal proof is the two plans being
    // one, which holds under any semantics.
    let asked = if sets { "sets" } else { "bags" };
    if let Some(said) = rec.get("semantics").and_then(Value::as_str).filter(|s| *s != asked) {
        case.c_bucket = Some(ERROR.into());
        case.c_note = format!("the driver answered under {said} semantics, asked for {asked}");
        return;
    }
    // A proof or a model is about the pair as the case's dialect reads it, or it is not this case's.
    if let Some(why) = super::other_dialect(rec, case.dialect).filter(|_| matches!(bucket, PROVED | PROVED_LITERAL | MODEL)) {
        case.c_bucket = Some(ERROR.into());
        case.c_note = why;
        return;
    }
    // Nor is it this case's where the driver does not say it read the plan's binding.
    if let Some(why) =
        super::other_binding(rec, case.binding).filter(|_| matches!(bucket, PROVED | PROVED_LITERAL | MODEL))
    {
        case.c_bucket = Some(ERROR.into());
        case.c_note = why;
        return;
    }
    if sets {
        bucket = match bucket {
            PROVED => PROVED_SETS,
            MODEL => MODEL_SETS,
            other => other,
        };
    }
    // A row cut off at the cap arrives as `UNKNOWN`; `killed` tells it from one cvc5 gave up on.
    // A proof or a model that landed on the boundary is still a claim.
    if flag("killed") && !matches!(bucket, PROVED | PROVED_LITERAL | MODEL | PROVED_SETS | MODEL_SETS) {
        bucket = TIMEOUT;
    }
    if case.gathered() {
        bucket = gathered(bucket);
    } else if case.unordered() {
        bucket = unordered(bucket);
    }
    case.c_bucket = Some(bucket.to_string());
    let text = |k: &str| rec.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    case.c_note = match bucket {
        MODEL | MODEL_SETS if case.keyed() => keyed_model(&text("counterexample")),
        MODEL | MODEL_SETS => text("counterexample").unwrap_or_default(),
        NO_PROOF if rec.get("model").is_some() => {
            candidate(&text("model_inexact"), &text("counterexample"))
        }
        NO_PROOF => text("incomparable").or_else(|| text("unknown")).unwrap_or_default(),
        UNSUPPORTED => text("refused").unwrap_or_default(),
        _ => text("error").or_else(|| text("refused")).map(|s| tail(&s)).unwrap_or_default(),
    };
}

/// The driver's job for a case: the lowered plan under the case's name, one line. The plan's text
/// goes in as it is -- it is JSON already, and real plans nest past serde_json's default depth --
/// with its line breaks taken out, so the job stays one line.
pub fn write_job(name: &str, plan: &Path, job: &Path) -> std::io::Result<()> {
    let text = std::fs::read_to_string(plan)?;
    let ir: String = text.lines().map(str::trim).collect();
    if ir.is_empty() {
        return Err(std::io::Error::other("the plan is empty"));
    }
    let name = serde_json::to_string(name).map_err(std::io::Error::other)?;
    std::fs::write(job, format!("{{\"name\":{name},\"ir\":{ir}}}\n"))
}

pub enum Answer {
    Row(Value),
    CutOff,
    Failed(String),
}

/// The time a case with `remaining_ms` left gives the driver, in milliseconds: the limit of the row
/// (`--timeout-ms`, at most the axis's own `cap_ms`) and the grace after it (`--grace-ms`), at
/// which the driver writes the row itself and exits. The limit is two graces short of the
/// deadline: one for a cvc5 on its way back, one for the driver to write its row before the
/// process is killed. The grace is short, a quarter of a second at most. A cvc5 that ignores its
/// limit does not come back in any grace (#514), so a longer one only makes each such row cost
/// more, and takes the same time from every row's limit.
fn budget(remaining_ms: u64, cap_ms: Option<u64>) -> (u64, u64) {
    let grace = (remaining_ms / 20).clamp(50, 250);
    let limit = remaining_ms.saturating_sub(2 * grace).max(1).min(cap_ms.unwrap_or(u64::MAX));
    (limit, grace)
}

/// sqleq-cvc5 on one job, within `timeout_s`: the row's limit is set a moment short of it
/// (`budget`), and the driver ends the row there itself, so it can write it; the process-group
/// kill at the deadline is the backstop. The process's address space is capped at the driver's
/// `mem_bytes`, when set.
pub fn cvc5_one(driver: &Cvc5Driver, name: &str, job: &Path, out: &Path, cap_ms: Option<u64>, timeout_s: f64) -> Answer {
    let _ = std::fs::remove_file(out);
    let remaining_ms = if timeout_s.is_finite() { (timeout_s * 1000.0) as u64 } else { u64::MAX };
    if remaining_ms == 0 {
        return Answer::CutOff;
    }
    let (limit, grace) = budget(remaining_ms, cap_ms);
    let mut argv = driver.cmd();
    argv.extend([
        job.to_string_lossy().into_owned(),
        out.to_string_lossy().into_owned(),
        format!("--timeout-ms={limit}"),
        format!("--grace-ms={grace}"),
    ]);
    let cwd = job.parent().unwrap_or(Path::new("."));
    let r = crate::check::proc::run_limited(&argv, Some(cwd), &[], timeout_s.is_finite().then_some(timeout_s), driver.mem_bytes);
    if let Some(row) = answered(out).remove(name) {
        return Answer::Row(row);
    }
    if r.timed_out {
        return Answer::CutOff;
    }
    Answer::Failed(died(r.rc, &r.err))
}

/// Why a driver that wrote no row stopped. One that a signal ended is cvc5 aborting on an internal
/// error: the note is the signal and the first line cvc5 wrote, which names what failed, where
/// the last line of such a report is advice (#419 was noted as ``Run with `--check-models -v' for
/// additional diagnostics.``). Any other is the last line of its stderr, or its exit code.
fn died(rc: i32, err: &str) -> String {
    if rc < 0 {
        let first: String = err.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").chars().take(200).collect();
        let sep = if first.is_empty() { "" } else { ": " };
        return format!("sqleq-cvc5 died (signal {}){sep}{first}", -rc);
    }
    let why = tail(err);
    if why.is_empty() {
        format!("sqleq-cvc5 exit {rc}")
    } else {
        why
    }
}

/// An answer onto its case, into the fields of the axis `driver` is: cvc5-bounded's when it
/// bounds the tables.
pub fn settle(case: &mut Case, answer: Answer, driver: &Cvc5Driver) {
    let bounded = driver.bound.is_some();
    match answer {
        Answer::Row(row) if bounded => attach_bounded(case, &row),
        Answer::Row(row) => attach(case, &row, driver.sets()),
        Answer::CutOff => {
            let slot = case.cvc5_slot(bounded);
            *slot.bucket = Some(TIMEOUT.into());
            *slot.note = "still running at the deadline".into();
        }
        Answer::Failed(why) => {
            let slot = case.cvc5_slot(bounded);
            *slot.bucket = Some(ERROR.into());
            *slot.note = why;
        }
    }
}

/// The file a driver writes its row for a case to, in `dir`: the two cvc5 axes read one job, and
/// each writes a file of its own.
pub fn results_path(dir: &Path, name: &str, driver: &Cvc5Driver) -> std::path::PathBuf {
    let slug = ss_slug(name);
    dir.join(if driver.bound.is_some() { format!("{slug}.bounded.jsonl") } else { format!("{slug}.results.jsonl") })
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Stats {
    pub rows: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wall_s: Option<f64>,
}

/// Ask cvc5 about every case whose plan was packaged in `dir`, `jobs` at a time, each within
/// `timeout_s`, and attach the answers in place -- into the fields of the axis `driver` is --
/// calling `done` on each case as its answer lands. A case with no job -- refused, or not lowered --
/// is `unsupported`, with the frontend's reason.
pub fn run_cvc5(
    cases: &mut [Case],
    dir: &Path,
    driver: &Cvc5Driver,
    jobs: usize,
    cap_ms: Option<u64>,
    timeout_s: f64,
    done: &(dyn Fn(&Case) + Sync),
) -> Stats {
    let t0 = Instant::now();
    let bounded = driver.bound.is_some();
    for case in cases.iter_mut() {
        let job = dir.join(format!("{}.job.jsonl", ss_slug(&case.name)));
        if !job.exists() && case.cvc5_bucket(bounded).is_none() {
            let why = tail(&case.message);
            let slot = case.cvc5_slot(bounded);
            *slot.bucket = Some(UNSUPPORTED.into());
            *slot.note = if why.is_empty() { "no plan to encode".into() } else { why };
        }
    }
    let todo: Vec<Mutex<&mut Case>> =
        cases.iter_mut().filter(|c| c.cvc5_bucket(bounded).is_none()).map(Mutex::new).collect();
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..jobs.max(1).min(todo.len().max(1)) {
            s.spawn(|| loop {
                let k = next.fetch_add(1, Ordering::Relaxed);
                let Some(slot) = todo.get(k) else { break };
                let mut c = slot.lock().unwrap_or_else(|e| e.into_inner());
                let job = dir.join(format!("{}.job.jsonl", ss_slug(&c.name)));
                let out = results_path(dir, &c.name, driver);
                // The bound the case's own header names, under `--expect pinned`.
                let own = c.cvc5_bound.filter(|_| bounded).map(|n| Cvc5Driver { bound: Some(n), ..driver.clone() });
                let a = cvc5_one(own.as_ref().unwrap_or(driver), &c.name, &job, &out, cap_ms, timeout_s);
                settle(&mut c, a, driver);
                done(&c);
            });
        }
    });
    Stats { rows: todo.len(), wall_s: Some(crate::check::util::round(t0.elapsed().as_secs_f64(), 3)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_driver_a_signal_ended_is_noted_by_the_signal_and_cvc5s_first_line() {
        let report = "\nFatal failure within void cvc5::internal::smt::CheckModels::checkModel() at check_models.cpp:251\n\
                      Internal error detected SolverEngine::checkModel(): ERRORS SATISFYING ASSERTIONS WITH MODEL\n\
                      Run with `--check-models -v' for additional diagnostics.\n";
        assert_eq!(
            died(-6, report),
            "sqleq-cvc5 died (signal 6): Fatal failure within void cvc5::internal::smt::CheckModels::checkModel() at \
             check_models.cpp:251"
        );
        assert_eq!(died(-9, ""), "sqleq-cvc5 died (signal 9)");
        assert_eq!(died(-11, &"x".repeat(500)), format!("sqleq-cvc5 died (signal 11): {}", "x".repeat(200)));
        // An exit is noted as it was: the last line it wrote, or the code.
        assert_eq!(died(2, "usage: sqleq-cvc5 ...\nerror: no such file\n"), "error: no such file");
        assert_eq!(died(1, " \n"), "sqleq-cvc5 exit 1");
    }

    #[test]
    fn rows_bucket_and_only_a_model_refutes() {
        let rows = [
            (json!({"verdict": "EQ"}), PROVED, ""),
            (json!({"verdict": "EQ", "literal": true}), PROVED_LITERAL, ""),
            (json!({"verdict": "NEQ", "model": {"tables": []}, "counterexample": "t=[(1)]"}), MODEL, "t=[(1)]"),
            (json!({"verdict": "NEQ", "model": {"tables": []}, "model_exact": true, "counterexample": "t=[(1)]"}), MODEL, "t=[(1)]"),
            (
                json!({"verdict": "NEQ", "model": {"tables": []}, "model_exact": false, "counterexample": "t=[(1)]"}),
                NO_PROOF,
                "candidate model, under uninterpreted symbols: t=[(1)]",
            ),
            // The driver's own reason, where it gives one (#462).
            (
                json!({"verdict": "NEQ", "model": {"tables": []}, "model_exact": false, "model_inexact": "the plan lacks t: CHECK (a > 0)", "counterexample": "t=[(1)]"}),
                NO_PROOF,
                "candidate model, the plan lacks t: CHECK (a > 0): t=[(1)]",
            ),
            (json!({"verdict": "NEQ", "incomparable": "the two queries return 1 and 2 columns"}), NO_PROOF, "the two queries return 1 and 2 columns"),
            (json!({"verdict": "UNKNOWN", "unknown": "TIMEOUT"}), NO_PROOF, "TIMEOUT"),
            (json!({"verdict": "UNKNOWN", "killed": true}), TIMEOUT, ""),
            (json!({"verdict": "NEQ", "model": {"tables": []}, "killed": true}), MODEL, ""),
            (json!({"verdict": "NOTRANS", "refused": "correlated"}), UNSUPPORTED, "correlated"),
            (json!({"verdict": "HANG", "killed": true}), TIMEOUT, ""),
            (json!({"verdict": "ERROR", "error": "a\nb"}), ERROR, "b"),
        ];
        for (rec, want, note) in rows {
            let mut c = Case::new("x", "x");
            attach(&mut c, &rec, false);
            assert_eq!(c.c_bucket.as_deref(), Some(want), "{rec}");
            assert_eq!(c.c_note, note, "{rec}");
        }
    }

    /// On a pair whose two final orderings the frontend does not show the same, either axis's
    /// proof is one of the rows (#474). A model is a model, and `proved-sets` claims nothing.
    #[test]
    fn a_proof_of_a_pair_whose_order_is_not_shown_the_same_is_of_the_rows() {
        let unordered = || {
            let mut c = Case::new("x", "x");
            c.order = Some(crate::Order::Unordered(crate::Unordered::Differs));
            c
        };
        let rows = [
            (json!({"verdict": "EQ"}), false, PROVED_UNORDERED),
            (json!({"verdict": "EQ", "literal": true}), false, PROVED_LITERAL_UNORDERED),
            (json!({"verdict": "NEQ", "model": {"tables": []}, "counterexample": "t=[(1)]"}), false, MODEL),
            (json!({"verdict": "UNKNOWN"}), false, NO_PROOF),
            (json!({"verdict": "EQ", "semantics": "sets"}), true, PROVED_SETS),
            (json!({"verdict": "EQ", "literal": true, "semantics": "sets"}), true, PROVED_LITERAL_UNORDERED),
        ];
        for (rec, sets, want) in rows {
            let mut c = unordered();
            attach(&mut c, &rec, sets);
            assert_eq!(c.c_bucket.as_deref(), Some(want), "{rec}");
        }
        let bounded = [
            (json!({"verdict": "EQ", "literal": true, "bound": 3}), PROVED_LITERAL_UNORDERED),
            (json!({"verdict": "BOUNDED", "bound": 3}), NO_MODEL),
            (json!({"verdict": "NEQ", "model": {"tables": []}, "bound": 1}), MODEL),
        ];
        for (rec, want) in bounded {
            let mut c = unordered();
            attach_bounded(&mut c, &rec);
            assert_eq!(c.b_bucket.as_deref(), Some(want), "{rec}");
        }
        // Shown the same, a proof is a proof.
        let mut c = Case::new("x", "x");
        c.order = Some(crate::Order::Same);
        attach(&mut c, &json!({"verdict": "EQ"}), false);
        assert_eq!(c.c_bucket.as_deref(), Some(PROVED));
        for bucket in [PROVED_UNORDERED, PROVED_LITERAL_UNORDERED] {
            assert!(ORDER.contains(&bucket));
            assert!(crate::check::suite::words("cvc5").contains(&bucket));
        }
        assert!(BOUNDED_ORDER.contains(&PROVED_LITERAL_UNORDERED));
        assert!(crate::check::suite::words("cvc5-bounded").contains(&PROVED_LITERAL_UNORDERED));
    }

    /// On a plan lowered under the gather rule either axis's proof is one of the pair that rule
    /// binds, where the driver's row says it read the plan under the rule. A model is a model, of
    /// the plan as every model is; a proof or a model whose row echoes no binding is of no plan
    /// this case knows.
    #[test]
    fn a_proof_of_a_plan_lowered_under_the_gather_rule_is_of_the_pair_the_rule_binds() {
        let gathered = || {
            let mut c = Case::new("x", "x");
            c.binding = crate::ir::Binding::Gather;
            c.order = Some(crate::Order::Unordered(crate::Unordered::Differs));
            c
        };
        let model = |binding: Value| json!({"verdict": "NEQ", "model": {"tables": []}, "model_exact": true, "counterexample": "t=[(1)]", "binding": binding});
        let rows = [
            (json!({"verdict": "EQ", "binding": "gather"}), false, PROVED_GATHER),
            (json!({"verdict": "EQ", "literal": true, "binding": "gather"}), false, PROVED_LITERAL_GATHER),
            (model(json!("gather")), false, MODEL),
            (json!({"verdict": "UNKNOWN"}), false, NO_PROOF),
            (json!({"verdict": "EQ", "semantics": "sets", "binding": "gather"}), true, PROVED_SETS),
            (json!({"verdict": "EQ"}), false, ERROR),
            (json!({"verdict": "EQ", "literal": true}), false, ERROR),
            (json!({"verdict": "EQ", "binding": "scatter"}), false, ERROR),
            (model(json!("index")), false, ERROR),
            (json!({"verdict": "NEQ", "model": {"tables": []}, "model_exact": true, "counterexample": "t=[(1)]"}), false, ERROR),
        ];
        for (rec, sets, want) in rows {
            let mut c = gathered();
            attach(&mut c, &rec, sets);
            assert_eq!(c.c_bucket.as_deref(), Some(want), "{rec}");
        }
        let bounded = [
            (json!({"verdict": "EQ", "literal": true, "bound": 3, "binding": "gather"}), PROVED_LITERAL_GATHER),
            (json!({"verdict": "BOUNDED", "bound": 3}), NO_MODEL),
            (json!({"verdict": "NEQ", "model": {"tables": []}, "model_exact": true, "bound": 1, "binding": "gather"}), MODEL),
            (json!({"verdict": "EQ", "literal": true, "bound": 3}), ERROR),
            (json!({"verdict": "NEQ", "model": {"tables": []}, "model_exact": true, "bound": 1}), ERROR),
        ];
        for (rec, want) in bounded {
            let mut c = gathered();
            attach_bounded(&mut c, &rec);
            assert_eq!(c.b_bucket.as_deref(), Some(want), "{rec}");
        }
        // A plan with `$N` bound alike, answered as one lowered under the rule.
        let mut c = Case::new("x", "x");
        attach(&mut c, &json!({"verdict": "EQ", "binding": "gather"}), false);
        assert_eq!(c.c_bucket.as_deref(), Some(ERROR));
        assert!(c.c_note.contains("under the gather rule"), "{}", c.c_note);
        for bucket in [PROVED_GATHER, PROVED_LITERAL_GATHER] {
            assert!(ORDER.contains(&bucket));
            assert!(crate::check::suite::words("cvc5").contains(&bucket));
        }
        assert!(BOUNDED_ORDER.contains(&PROVED_LITERAL_GATHER));
        assert!(crate::check::suite::words("cvc5-bounded").contains(&PROVED_LITERAL_GATHER));
    }

    /// A plan that carries the values its two queries sort by (#474): a proof of it is a proof
    /// of the pair, with no `-unordered` on it. A model of it is a `model`, of the plan as every
    /// model is, and its note says that the two may differ on it in a key alone.
    #[test]
    fn a_plan_with_the_sort_keys_in_it_is_answered_in_the_plain_words() {
        let keyed = || {
            let mut c = Case::new("x", "x");
            c.order = Some(crate::Order::Keys);
            c
        };
        let model = json!({"verdict": "NEQ", "model": {"tables": []}, "counterexample": "t=[(1)]"});
        let mut c = keyed();
        attach(&mut c, &model, false);
        assert_eq!(c.c_bucket.as_deref(), Some(MODEL));
        assert_eq!(c.c_note, "of the plan with the sort keys as columns, where a key alone may differ: t=[(1)]");
        let mut c = keyed();
        attach_bounded(&mut c, &json!({"verdict": "NEQ", "model": {"tables": []}, "counterexample": "t=[(1)]", "bound": 1}));
        assert_eq!(c.b_bucket.as_deref(), Some(MODEL));
        assert!(c.b_note.starts_with("of the plan with the sort keys as columns") && c.b_note.ends_with("t=[(1)]"), "{}", c.b_note);
        for (rec, want) in [(json!({"verdict": "EQ"}), PROVED), (json!({"verdict": "EQ", "literal": true}), PROVED_LITERAL)] {
            let mut c = keyed();
            attach(&mut c, &rec, false);
            assert_eq!(c.c_bucket.as_deref(), Some(want), "{rec}");
        }
        let mut c = keyed();
        attach_bounded(&mut c, &json!({"verdict": "BOUNDED", "bound": 3}));
        assert_eq!(c.b_bucket.as_deref(), Some(NO_MODEL));
        // On a pair with no sort key in its plan the note is the rows.
        let mut c = Case::new("x", "x");
        c.order = Some(crate::Order::Same);
        attach(&mut c, &model, false);
        assert_eq!((c.c_bucket.as_deref(), c.c_note.as_str()), (Some(MODEL), "t=[(1)]"));
    }

    /// Under set semantics a proof and a model are words of their own, which neither claim nor
    /// refute; a literal proof is the two plans being one, under either semantics. The semantics is
    /// the harness's: a row that says it was encoded under the other is an error.
    #[test]
    fn set_semantics_answers_claim_nothing() {
        let rows = [
            (json!({"verdict": "EQ", "semantics": "sets"}), true, PROVED_SETS),
            (json!({"verdict": "EQ"}), true, PROVED_SETS),
            (json!({"verdict": "NEQ", "model": {"tables": []}, "semantics": "sets"}), true, MODEL_SETS),
            (json!({"verdict": "EQ", "literal": true, "semantics": "sets"}), true, PROVED_LITERAL),
            (json!({"verdict": "EQ", "semantics": "bags"}), false, PROVED),
            (json!({"verdict": "EQ", "semantics": "sets"}), false, ERROR),
            (json!({"verdict": "EQ", "semantics": "bags"}), true, ERROR),
        ];
        for (rec, sets, want) in rows {
            let mut c = Case::new("x", "x");
            attach(&mut c, &rec, sets);
            assert_eq!(c.c_bucket.as_deref(), Some(want), "{rec} sets={sets}");
        }
    }

    /// Under `--bound` only a model refutes; `BOUNDED` is `no-model`, which claims nothing, and an
    /// `EQ` is a proof only when the two plans are one.
    #[test]
    fn bounded_rows_bucket_into_their_own_fields() {
        let rows = [
            (json!({"verdict": "NEQ", "model": {"tables": []}, "model_exact": true, "counterexample": "t=[(1)]", "bound": 1}), MODEL, "t=[(1)]"),
            (json!({"verdict": "BOUNDED", "bound": 3}), NO_MODEL, "none with at most 3 rows a table"),
            (json!({"verdict": "BOUNDED", "bound": 1}), NO_MODEL, "none with at most 1 row a table"),
            (json!({"verdict": "UNKNOWN", "unknown": "TIMEOUT", "bound": 2}), UNKNOWN, "TIMEOUT, after none with at most 2 rows a table"),
            (json!({"verdict": "UNKNOWN", "unknown": "TIMEOUT", "bound": 0}), UNKNOWN, "TIMEOUT"),
            (json!({"verdict": "UNKNOWN", "killed": true, "bound": 1}), TIMEOUT, "after none with at most 1 row a table"),
            // A search the driver stopped waiting for says how far it got, and one that got nowhere says nothing.
            (json!({"verdict": "HANG", "killed": true, "bound": 2}), TIMEOUT, "after none with at most 2 rows a table"),
            (json!({"verdict": "HANG", "killed": true}), TIMEOUT, ""),
            (
                json!({"verdict": "NEQ", "model": {"tables": []}, "model_exact": false, "counterexample": "t=[(1)]"}),
                UNKNOWN,
                "candidate model, under uninterpreted symbols: t=[(1)]",
            ),
            (
                json!({"verdict": "NEQ", "model": {"tables": []}, "model_exact": false, "model_inexact": "the plan lacks t: CHECK (a > 0)", "counterexample": "t=[(1)]", "bound": 1}),
                UNKNOWN,
                "candidate model, the plan lacks t: CHECK (a > 0): t=[(1)]",
            ),
            (json!({"verdict": "EQ", "literal": true}), PROVED_LITERAL, ""),
            (json!({"verdict": "EQ"}), ERROR, "the driver proved: it was not run with --bound"),
            (json!({"verdict": "NOTRANS", "refused": "correlated"}), UNSUPPORTED, "correlated"),
        ];
        for (rec, want, note) in rows {
            let mut c = Case::new("x", "x");
            attach_bounded(&mut c, &rec);
            assert_eq!(c.b_bucket.as_deref(), Some(want), "{rec}");
            assert_eq!(c.b_note, note, "{rec}");
            assert!(c.c_bucket.is_none(), "{rec}: the cvc5 axis's fields are left alone");
        }
    }

    /// The driver has nearly all of the case's time, and its grace does not grow with the case's.
    #[test]
    fn a_case_gives_the_driver_its_time_but_half_a_second() {
        assert_eq!(budget(60_000, None), (59_500, 250));
        assert_eq!(budget(600_000, None), (599_500, 250));
        assert_eq!(budget(5_000, None), (4_500, 250));
        // A short case keeps a twentieth of its time for each grace, 50 ms at least.
        assert_eq!(budget(2_000, None), (1_800, 100));
        assert_eq!(budget(100, None), (1, 50));
        // The axis's own limit, where it is the shorter: the row ends a grace after it.
        assert_eq!(budget(60_000, Some(4_000)), (4_000, 250));
        assert_eq!(budget(3_000, Some(4_000)), (2_700, 150));
        // No deadline: the limit and the grace still add up.
        let (limit, grace) = budget(u64::MAX, None);
        assert_eq!(limit.checked_add(grace), Some(u64::MAX - 250));
    }

    #[test]
    fn the_job_is_the_plan_under_the_name() {
        let dir = crate::check::util::TempDir::new("sqleq-cvc5-job-").unwrap();
        let plan = dir.path().join("p.json");
        std::fs::write(&plan, r#"{"schemas": [], "queries": [{"scan": 0}, {"scan": 0}]}"#).unwrap();
        let job = dir.path().join("p.job.jsonl");
        write_job("a/b.sql", &plan, &job).unwrap();
        let line: Value = serde_json::from_str(std::fs::read_to_string(&job).unwrap().trim()).unwrap();
        assert_eq!(line["name"], "a/b.sql");
        assert_eq!(line["ir"]["queries"][0], json!({"scan": 0}));
    }
}
