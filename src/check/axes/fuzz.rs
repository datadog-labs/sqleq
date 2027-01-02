// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The fuzz axis.
//!
//! sqleq-fuzz is the only axis that can refute: it runs both statements on random instances in
//! the pair's own database -- PostgreSQL, or MySQL for a pair written in MySQL -- and compares the
//! results: the rows, and, where a query ends in an `ORDER BY`, the order they come in. It reads
//! the pair file itself and binds `$N` on its own, so it needs no frontend and
//! ignores the catalog header. The trial budget is always passed explicitly
//! -- the tool's defaults are free to change, and a pinned `no-counterexample` is only a claim about
//! one budget. The seed is the caller's to choose (`--fuzz-seed`): another seed draws other
//! instances, so it can refute a pair the default one finds nothing on. A pin is a claim at the
//! default seed, and a pinned run takes no other. So is the time past those trials
//! (`--fuzz-budget`): sqleq-fuzz then goes on with further rounds where the trials found nothing
//! ([`more_args`]), which a pinned run and a portfolio never ask for.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use serde::Serialize;
use serde_json::{json, Value};

use crate::check::case::Case;
use crate::check::inputs::CorpusRow;
use crate::check::util::{abspath, tail};

/// The trials each pair gets.
pub const FUZZ_TRIALS: u32 = 120;
/// The rows each table of an instance gets.
const FUZZ_ROWS: u32 = 5;
/// The seed every pin was blessed at, and the one a run takes unless `--fuzz-seed` names another.
pub const DEFAULT_SEED: u64 = 0;

/// The budget sqleq-fuzz is given, as its arguments: the trials and the rows, which are fixed, and
/// the seed.
fn budget_args(seed: u64) -> Vec<String> {
    ["--trials", &FUZZ_TRIALS.to_string(), "--rows", &FUZZ_ROWS.to_string(), "--seed", &seed.to_string()]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

/// The engine that judges a pair written in `dialect`: the database whose SQL it is. The one
/// mapping for `sqleq-check`, which names the engine from a case's dialect, and for `sqleq-fuzz`
/// itself, which names it from a pair file's header.
pub fn engine(dialect: crate::Dialect) -> &'static str {
    match dialect {
        crate::Dialect::Postgres => "postgres",
        crate::Dialect::MySql => "mysql",
        crate::Dialect::Sqlite => "sqlite",
    }
}

/// What sqleq-fuzz is given for a pair written in `dialect`: the budget, the engine, and, when
/// `ordered` is off (`--order ignore`), that it is not to look at the order of the two lists.
///
/// The engine is always named, and by the pair's dialect alone: an engine's verdict is a claim
/// about the database it ran the pair on. The DuckDB engine answers as DuckDB evaluates the pair,
/// so a counterexample from it is no evidence for a portfolio or an alarm, and a MySQL
/// counterexample says nothing about a pair a prover read as PostgreSQL. `SQLEQ_FUZZ_ENGINE` must
/// not be able to swap either in.
pub fn fuzz_args(seed: u64, dialect: crate::Dialect, ordered: bool) -> Vec<String> {
    let mut args = budget_args(seed);
    args.extend(["--engine".to_string(), engine(dialect).to_string()]);
    args.extend(order_args(ordered));
    args
}

/// `--budget SECONDS` for a run that gives sqleq-fuzz a budget (`--fuzz-budget`), and nothing for
/// one that does not, which asks it exactly what every run before the option did.
///
/// With a budget, a pair the fixed trials found no counterexample for is run on further rounds,
/// of larger tables and of other seeds, until it has had that long (`crate::fuzz::Further`).
/// Those count toward nothing: the answer changes only by a counterexample, and the record then
/// names the round it is from ([`fuzz_one`]).
pub fn more_args(budget: Option<f64>) -> Vec<String> {
    budget.map(|b| vec!["--budget".to_string(), b.to_string()]).unwrap_or_default()
}

/// `--order ignore` when `ordered` is off, and nothing when it is on: sqleq-fuzz's default, so a
/// run that reads the order asks it exactly what a run before #474 did.
fn order_args(ordered: bool) -> Vec<String> {
    if ordered {
        Vec::new()
    } else {
        vec!["--order".to_string(), "ignore".to_string()]
    }
}

/// The arguments a whole run's report records: [`fuzz_args`] when every pair of the run is of one
/// dialect, and the budget alone when they are not -- each case's record names its own dialect
/// then, and with it the engine.
pub fn run_args(seed: u64, dialects: impl Iterator<Item = crate::Dialect>, ordered: bool) -> Vec<String> {
    let mut seen: Vec<crate::Dialect> = Vec::new();
    for d in dialects {
        if !seen.contains(&d) {
            seen.push(d);
        }
    }
    match seen.as_slice() {
        [] => fuzz_args(seed, crate::Dialect::Postgres, ordered),
        [one] => fuzz_args(seed, *one, ordered),
        _ => {
            let mut args = budget_args(seed);
            args.extend(order_args(ordered));
            args
        }
    }
}

/// Why an answer is not one about the pair, when it is not: sqleq-fuzz says which engine ran the
/// pair (`engine: mysql 8.4.13`), and `ran` is what it said.
///
/// Asking for an engine by name is not enough. A sqleq-fuzz from before an engine existed takes
/// its name for another's, and its verdict is then about another database than the one the pair is
/// written for. So an answer that names another engine than the pair's is refused, and so is one
/// that names none, for a pair that is not PostgreSQL's: every sqleq-fuzz that has the MySQL engine
/// says so. A PostgreSQL pair's answer may still name none, as answers did before the line.
fn other_engine(ran: Option<&str>, dialect: crate::Dialect) -> Option<String> {
    let asked = engine(dialect);
    match ran {
        Some(ran) if ran.split_whitespace().next() == Some(asked) => None,
        Some(ran) => {
            Some(format!("sqleq-fuzz ran the pair on {ran}, and the pair is written in {}", dialect.name()))
        }
        None if dialect.pick(crate::ByDialect { postgres: true, mysql: false, sqlite: false }) => None,
        None => Some(format!(
            "sqleq-fuzz does not say which engine ran the pair, and the pair is written in {}",
            dialect.name()
        )),
    }
}

/// The label's kind is the part before the first `:` (`ERROR:…`, `PARAM-MISALIGNED:…`).
fn word_of(kind: &str) -> &'static str {
    match kind {
        "NOT-EQUIVALENT" => "counterexample",
        // An instance on which the two queries returned the same rows, and one of them in an order
        // the other's `ORDER BY` never gives (`crate::fuzz::Verdict::NotEquivalentOrder`).
        "NOT-EQUIVALENT-ORDER" => "counterexample-order",
        "NO-COUNTEREXAMPLE" => "no-counterexample",
        // The same, of a pair whose two lists the frontend does not show ordered alike, and that
        // no trial told apart: sqleq-fuzz says so itself (`crate::fuzz::Verdict::label_ordered`).
        "NO-COUNTEREXAMPLE-UNORDERED" => "no-counterexample-unordered",
        // The same two answers about a pair it ran under the gather rule (docs/LEAN.md).
        "NOT-EQUIVALENT-GATHER" => "counterexample-gather",
        "NO-COUNTEREXAMPLE-GATHER" => "no-counterexample-gather",
        "PARAM-MISALIGNED" => "param-misaligned",
        "NOT-COMPARABLE" => "not-comparable",
        "NONDET-SKIP" => "nondet-skip",
        "NO-SCHEMA" => "no-schema",
        "NO-TABLES" => "no-tables",
        _ => "error",
    }
}

/// What sqleq-fuzz tests: a pair file, or a corpus row.
pub enum Pair<'a> {
    File(&'a str),
    Row(&'a CorpusRow),
}

impl<'a> Pair<'a> {
    pub fn of(case: &'a Case) -> Option<Pair<'a>> {
        match &case.row {
            Some(r) => Some(Pair::Row(r)),
            None if case.is_sql() => Some(Pair::File(&case.path)),
            None => None,
        }
    }
}

/// One answer: the label's kind, the counterexample or the reason, the wall time, and sqleq-fuzz's
/// own record -- the full label, and how many trials really compared both sides when not all did.
pub struct Answer {
    pub word: String,
    pub note: String,
    pub ms: u64,
    pub raw: Option<Value>,
}

impl Answer {
    pub fn attach(self, c: &mut Case) {
        (c.f_verdict, c.f_note, c.f_ms, c.f_raw) = (Some(self.word), self.note, Some(self.ms), self.raw);
    }
}

/// sqleq-fuzz on one pair. A corpus row goes through its `row` mode, handed the row as a one-row
/// CSV: that is the code its `csv` mode runs on every row, raw DDL and all, so a row is fuzzed here
/// exactly as it is in a whole-corpus run.
///
/// A seed other than the default is written into the answer's record, so a result file says which
/// seed each of its answers is from. So is a `budget` ([`more_args`]), and the further round a
/// counterexample is from, where it is from one: such an answer is not one the fixed trials give.
///
/// `dialect` is the pair's, and picks the engine ([`fuzz_args`]); `ordered` is off under
/// `--order ignore`.
pub fn fuzz_one(
    fuzz_bin: &str,
    pair: Pair,
    timeout_s: f64,
    seed: u64,
    budget: Option<f64>,
    dialect: crate::Dialect,
    ordered: bool,
) -> Answer {
    let tmp;
    let (argv_tail, dir): (Vec<String>, std::path::PathBuf) = match pair {
        Pair::File(path) => {
            let path = abspath(Path::new(path));
            let dir = path.parent().unwrap_or(Path::new("/")).to_path_buf();
            (vec!["file".into(), path.to_string_lossy().into_owned()], dir)
        }
        Pair::Row(row) => {
            tmp = match crate::check::util::TempDir::new("sqleq-fuzz-row-") {
                Ok(t) => t,
                Err(e) => return Answer { word: "error".into(), note: format!("no temporary directory: {e}"), ms: 0, raw: None },
            };
            if let Err(e) = row.write_csv(tmp.path(), "row.csv") {
                return Answer { word: "error".into(), note: format!("cannot write the row: {e}"), ms: 0, raw: None };
            }
            (vec!["row".into(), "row.csv".into(), "0".into()], tmp.path().to_path_buf())
        }
    };
    let mut argv = vec![fuzz_bin.to_string()];
    argv.extend(argv_tail);
    argv.extend(fuzz_args(seed, dialect, ordered));
    argv.extend(more_args(budget));
    let r = crate::check::proc::run_cmd(&argv, &dir, timeout_s, &[]);
    let ms = (r.wall * 1000.0) as u64;
    if r.timed_out {
        return Answer { word: "timeout".into(), note: String::new(), ms, raw: None };
    }
    let lines: Vec<&str> = r.out.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if r.rc != 0 || lines.is_empty() {
        let why = tail(&r.err);
        let note = if why.is_empty() { format!("sqleq-fuzz exit {}", r.rc) } else { why };
        return Answer { word: "error".into(), note, ms, raw: None };
    }
    let label = lines[0];
    let word = word_of(label.split(':').next().unwrap_or(""));
    let mut note = lines[1..]
        .iter()
        .find_map(|l| l.strip_prefix("counterexample: "))
        .unwrap_or("")
        .to_string();
    if note.is_empty() {
        if let Some((_, rest)) = label.split_once(':') {
            note = rest.trim().to_string();
        }
    }
    let mut raw = json!({ "label": label });
    if seed != DEFAULT_SEED {
        raw["seed"] = json!(seed);
    }
    if let Some(budget) = budget {
        raw["budget_s"] = json!(budget);
    }
    // The counterexample is a further round's: no trial of the fixed schedule found one.
    if let Some(round) = lines[1..].iter().find_map(|l| l.strip_prefix("further: ")) {
        raw["further"] = json!(round);
    }
    let ran = lines[1..].iter().find_map(|l| l.strip_prefix("engine: "));
    if let Some(note) = other_engine(ran, dialect) {
        return Answer { word: "error".into(), note, ms, raw: Some(raw) };
    }
    let partial = lines[1..].iter().find_map(|l| l.strip_prefix("partial: "));
    if let Some((ok, err)) = partial.and_then(|p| p.split_once(" trials compared both sides; last error: ")) {
        raw["ok_trials"] = ok.parse::<u64>().map_or(json!(ok), |n| json!(n));
        raw["trial_error"] = json!(err);
    }
    // What the verdict rests on beyond the DDL as written (`fuzz::pg::Timing::caveat`): a type
    // stood in for, a default dropped, a table no drawn row of was accepted. The last says every
    // trial compared the pair over that table empty, so it is kept in the record, and is the note
    // where there is no counterexample to show (#381).
    if let Some(caveat) = lines[1..].iter().find_map(|l| l.strip_prefix("caveat: ")) {
        raw["caveat"] = json!(caveat);
        if note.is_empty() {
            note = format!("caveat: {caveat}");
        }
    }
    // The error is the engine's refusal of one of the two statements as written, and not a failure of
    // sqleq-fuzz (#472). The word is `error` either way. The refusal is the last line and repeats the
    // first, so that no name or value in the lines between is taken for one.
    let error = label.strip_prefix("ERROR:").map(str::trim);
    let refusal = lines[1..].last().and_then(|l| l.strip_prefix("engine refused:")).map(str::trim);
    if refusal.is_some() && refusal == error {
        raw["engine_refused"] = json!(refusal);
    }
    // The frontend's finding about the two lists' order, as a plan spells it: why a label ends in
    // `-UNORDERED`, and what a `NOT-EQUIVALENT-ORDER` stands beside (`same`, or `unordered`).
    if let Some(order) = lines[1..].iter().find_map(|l| crate::Order::of_note(l)) {
        raw["order"] = order.to_json();
    }
    Answer { word: word.into(), note, ms, raw: Some(raw) }
}

/// The tables a case's fuzz verdict was reached over empty, if it says so: sqleq-fuzz's caveat
/// `no generated row of a, b was accepted` ([`fuzz_one`] keeps it in the record). A
/// `no-counterexample` with one compared the pair over those tables empty on every trial.
pub fn empty_tables(case: &Case) -> Option<&str> {
    let caveat = case.f_raw.as_ref()?.get("caveat")?.as_str()?;
    caveat.split("; ").find_map(|part| part.strip_prefix("no generated row of ")?.strip_suffix(" was accepted"))
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Stats {
    pub rows: usize,
    /// The pass's own wall time; a portfolio has no separate pass to time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wall_s: Option<f64>,
}

/// Run sqleq-fuzz over every case with a pair -- `.sql` files and corpus rows -- and attach its
/// verdicts in place, calling `done` on each case as its answer lands.
#[allow(clippy::too_many_arguments)]
pub fn run_fuzz(
    cases: &mut [Case],
    fuzz_bin: &str,
    jobs: usize,
    timeout_s: f64,
    seed: u64,
    budget: Option<f64>,
    ordered: bool,
    done: &(dyn Fn(&Case) + Sync),
) -> Stats {
    let t0 = Instant::now();
    let next = AtomicUsize::new(0);
    let shared: Vec<Mutex<&mut Case>> = cases.iter_mut().filter(|c| c.has_pair()).map(Mutex::new).collect();
    std::thread::scope(|s| {
        for _ in 0..jobs.max(1).min(shared.len().max(1)) {
            s.spawn(|| loop {
                let k = next.fetch_add(1, Ordering::Relaxed);
                let Some(slot) = shared.get(k) else { break };
                let mut c = slot.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(pair) = Pair::of(&c) {
                    let a = fuzz_one(fuzz_bin, pair, timeout_s, seed, budget, c.dialect, ordered);
                    a.attach(&mut c);
                    done(&c);
                }
            });
        }
    });
    Stats { rows: shared.len(), wall_s: Some(crate::check::util::round(t0.elapsed().as_secs_f64(), 3)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fuzz_says_itself_when_it_compared_two_lists_as_bags() {
        assert_eq!(word_of("NO-COUNTEREXAMPLE"), "no-counterexample");
        assert_eq!(word_of("NO-COUNTEREXAMPLE-UNORDERED"), "no-counterexample-unordered");
        assert_eq!(word_of("NOT-EQUIVALENT"), "counterexample");
        assert_eq!(word_of("NOT-EQUIVALENT-ORDER"), "counterexample-order");
        for word in ["no-counterexample", "no-counterexample-unordered", "counterexample-order"] {
            assert!(crate::check::suite::words("fuzz").contains(&word), "{word}");
        }
    }

    /// `--order ignore` is handed on, and a run that reads the order asks sqleq-fuzz exactly what a
    /// run from before the option did.
    #[test]
    fn the_order_is_asked_about_unless_ignored() {
        let pg = crate::Dialect::Postgres;
        let read = fuzz_args(DEFAULT_SEED, pg, true);
        assert!(!read.iter().any(|a| a == "--order"), "{read:?}");
        assert_eq!(read[read.len() - 2..], ["--engine", "postgres"]);
        let ignored = fuzz_args(DEFAULT_SEED, pg, false);
        assert_eq!(ignored[..read.len()], read[..]);
        assert_eq!(ignored[read.len()..], ["--order", "ignore"]);
        // A run's record says so too, also where its pairs are of two dialects.
        let both = || [pg, crate::Dialect::MySql].into_iter();
        assert!(!run_args(DEFAULT_SEED, both(), true).iter().any(|a| a == "--order"));
        assert!(run_args(DEFAULT_SEED, both(), false).ends_with(&["--order".to_string(), "ignore".to_string()]));
        assert!(run_args(DEFAULT_SEED, [pg].into_iter(), false).ends_with(&["--order".to_string(), "ignore".to_string()]));
    }

    /// A run with no `--fuzz-budget` asks sqleq-fuzz for nothing past its fixed trials.
    #[test]
    fn a_budget_is_asked_for_only_where_one_is_given() {
        assert!(more_args(None).is_empty());
        assert_eq!(more_args(Some(8.0)), ["--budget", "8"]);
        assert_eq!(more_args(Some(7.5)), ["--budget", "7.5"]);
    }
}
