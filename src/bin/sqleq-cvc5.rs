// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! `sqleq-cvc5`: the cvc5 encoding behind `sqleq-solver`'s command line and I/O contract, so a harness
//! drives it exactly as it drives `sqleq-solver`.
//!
//! ```text
//! sqleq-cvc5 <ir.jobs.jsonl> <results.jsonl> [--timeout-ms=N] [--grace-ms=N] [--semantics=bags|sets]
//!            [--opt=NAME=VALUE]... [--bound=N] [--no-check-models] [--smt2=DIR] [--dry-run]
//! sqleq-cvc5 --plan <input.json> [--name=N] [the same options]
//! ```
//!
//! Each job line is `{name, ir, ...}` -- the job `sqleq-frontend --sqlsolver` packages, or just a
//! name and an `Input`; `schema` and the rest are ignored, since the encoding reads the plan's own
//! `schemas`. Each result line, appended and flushed per row, is `{name, verdict, ms, killed,
//! literal?, refused?, error?, model?, counterexample?, semantics}` in `sqleq-solver`'s vocabulary:
//! `EQ` for `unsat` (`literal: true` when the two IR trees are identical, tier 0, which is never a
//! proof), `NEQ` for `sat` -- with the model's tables as `model`, one line of them as
//! `counterexample`, and `model_exact`, true when the problem had no uninterpreted symbol and the
//! plan lacks no constraint of the DDL that the model's rows may break (#462) and names
//! nothing it lacks of the statements ([`ir::Input::left_out`]), so that the model is a database of
//! the pair and nothing more; `model_inexact` says why when it is false -- `UNKNOWN` for cvc5's `unknown`, `NOTRANS` when the plan was not
//! encoded (`refused` says why, in `sqleq-solver`'s spelling where the reason is the IR reader's),
//! `ERROR` when a cvc5 call failed, `HANG`, and `TRANSLATED` under `--dry-run`. Progress goes to
//! stderr as `name verdict Nms`.
//!
//! `--timeout-ms` is the row's time, and the driver holds the row to it. cvc5 is given it as
//! `tlimit-per`, the budget of the one `check-sat`, and acts on it only while it searches: a check
//! that is preprocessing, or deep in one step of a theory, runs on for seconds or for minutes
//! (#514). So the driver does not wait for it: a row still running `--grace-ms` after the limit
//! is written as `HANG` and the process exits with status 3 -- `sqleq-solver`'s self-halt, which a
//! caller answers by resuming on a fresh process over the rows not yet written. The grace is
//! 250 ms unless given. It is there for a cvc5 that is on its way back at the limit, not for an
//! answer: every check seen to come back later than that came back `unknown`.
//!
//! `--semantics` picks bags (the default: SQL's own) or sets; each `--opt` is a further cvc5
//! `set-option`, `--opt=bags-deq-decompose=false` say; `--smt2=DIR` also writes each row's
//! problem as `DIR/<name>.smt2`, for re-checking with the `cvc5` binary.
//!
//! A model is checked before it is written: cvc5 is asked for the value of each assertion in it,
//! and a model in which one is `false` makes the row `UNKNOWN` (`cvc5's model does not satisfy the
//! problem: …`), where cvc5's own `check-models`, which is never set, would end the process.
//! `--no-check-models` writes the model unchecked.
//!
//! A string of a model is written with every character it has, between two quotes, as it is. One
//! the engine's text does not hold (U+0000 in PostgreSQL, a surrogate in either engine) makes the
//! driver ask cvc5 again, with every string of every table held to the engine's alphabet, within
//! what is left of `--timeout-ms`: the row is that second answer.
//!
//! `--bound=N` finds models instead of proofs: each table the queries read is a bag of exactly so
//! many symbolic rows, every size from 0 to `N`, smaller databases first, and the first `sat` is the
//! row's `NEQ`, its `bound` the most rows a table read holds in it. A table only a reference reaches
//! takes the rows the references into it need, which may be more. `unsat` for them all is
//! `BOUNDED`, with `bound: N`: no database that small tells the two queries apart, which is no
//! proof. `UNKNOWN`'s `bound` is the
//! largest size every database up to which was `unsat`; one that ran out of `--timeout-ms` before
//! the bound is `killed`, wherever the clock stopped, and so is a `HANG`, whose `bound` is the
//! largest size done when the driver stopped waiting. Bags only.
//!
//! `--plan` takes one `Input` JSON instead of a jobs file and prints the row to stdout. `--plan -`
//! reads the plan from the standard input.
//!
//! A plan that lists its pair's goals ([`ir::goals`]) is answered goal by goal, each plan of the
//! list as a problem of its own, and the plan's own two queries, which state the same pair, are
//! not read. The row is `EQ` where every goal is. A model of one goal is a model of the plan, a
//! database that tells its two queries apart, so the first is the row's `NEQ`. Otherwise the row
//! is that of the first goal that got neither. `goal` names the goal a row that is not `EQ` is
//! about. The goals share the row's time: each is given an even part of what is left when it
//! starts. Under `--bound`, `BOUNDED` and `bound` say what holds of every goal. A list this build
//! cannot read in full is `NOTRANS` (`goals:…`). With `--smt2`, each goal's problem is
//! `DIR/<name>.<goal>.smt2`.
//!
//! A goal that states an assumption ([`ir::Role::Assumption`]) is answered before the claims,
//! whatever its place in the list. The claims' plans state the pair only on a database where every
//! assumption's two queries are equal, so a model is one of the pair only once each assumption is
//! proved. A model of an assumption itself, and a model of a claim found while an assumption
//! stands unproved (always so under `--bound`, which proves nothing), is never `model_exact`, and
//! `model_inexact` names the assumption.
//!
//! The sources of two row slices that are taken for one table ([`sqleq::cvc5::check`]) are asked
//! about in a process of their own (#562). The driver starts itself again on the plan, with the
//! sources' time as its `--timeout-ms` and with `--sources=I,J[/I,J]...`, which names the two
//! slices by their places, and under those the slices of their sources that are asked about in
//! turn. That process answers for the sources and not for the plan, holds itself to its time as
//! any does, and is ended if it has not answered shortly after. So two sources that cvc5 is still
//! preprocessing at their limit cost the row that limit and not all its time. They are proved
//! where that process says `EQ` of the pair this one asked about (its row's `sources` is a print
//! of the pair it found, and carries no model), and not proved where it says anything else or
//! says nothing. Where no process can be started, the sources are asked about in the row's own
//! thread, as the library asks, and a note on stderr says so. `--sources` is the driver's own: it
//! takes `--plan` and none of `--bound`, `--smt2` and `--dry-run`.

use std::io::{BufRead, Read, Write};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sqleq::cvc5::{check_asking, check_bounded_with, smt2, sources_at, Bounded, Failure, Model, Options, Outcome};
use sqleq::cvc5::Semantics;
use sqleq::ir::{self, Input};
use sqleq::ir::identical_sides;

const USAGE: &str = "usage: sqleq-cvc5 <ir.jobs.jsonl> <results.jsonl> [--timeout-ms=N] [--grace-ms=N] [--semantics=bags|sets] \
[--opt=NAME=VALUE]... [--bound=N] [--no-check-models] [--smt2=DIR] [--dry-run]
       sqleq-cvc5 --plan <input.json> [--name=N] [the same options]";

#[derive(Serialize)]
struct Row {
    name: String,
    verdict: &'static str,
    ms: u128,
    killed: bool,
    semantics: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    literal: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    refused: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    /// cvc5's explanation of an `unknown`.
    #[serde(skip_serializing_if = "Option::is_none")]
    unknown: Option<String>,
    /// How the two queries' row shapes differ, on a `NEQ` that claims no model.
    #[serde(skip_serializing_if = "Option::is_none")]
    incomparable: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<Model>,
    /// Whether the problem had no uninterpreted symbol, so that `model` is a database and nothing
    /// more, and the plan lacks no constraint the model's rows may break and names nothing it
    /// lacks of the statements; under a symbol the model also fixes that symbol's values, with a
    /// constraint left out the engine may refuse its rows, and with something of the statements left
    /// out the two may do the same on it: in each case it is only a candidate.
    #[serde(skip_serializing_if = "Option::is_none")]
    model_exact: Option<bool>,
    /// Why `model_exact` is false, in words that follow "candidate model, ".
    #[serde(skip_serializing_if = "Option::is_none")]
    model_inexact: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    counterexample: Option<String>,
    /// The dialect the plan was lowered under, when it is not PostgreSQL ([`ir::dialect`]): the
    /// answer is about the pair as that dialect reads it.
    #[serde(skip_serializing_if = "Option::is_none")]
    dialect: Option<&'static str>,
    /// The binding the plan was lowered under, when it is not `$N` bound alike ([`ir::binding`]):
    /// the answer is about the pair as that binding relates its two statements' parameters.
    #[serde(skip_serializing_if = "Option::is_none")]
    binding: Option<&'static str>,
    /// Under `--bound`: the most rows a table the queries read held in the model (`NEQ`), the bound
    /// no model was found within (`BOUNDED`), or the last bound with none (`UNKNOWN`).
    #[serde(skip_serializing_if = "Option::is_none")]
    bound: Option<u32>,
    /// The goal the verdict is about, where the plan lists its goals and the row is not `EQ`.
    #[serde(skip_serializing_if = "Option::is_none")]
    goal: Option<String>,
    /// Under `--sources`: a print of the pair of sources the row is about ([`print_of`]), for the
    /// process that asked to compare with the print of the pair it asked about.
    #[serde(skip_serializing_if = "Option::is_none")]
    sources: Option<String>,
}

#[derive(Deserialize)]
struct Header {
    name: Option<String>,
}

/// The stack each row's thread runs on: translation recurses over the plan, and cvc5 recurses over
/// the terms it builds from it.
const WORKER_STACK: usize = 512 << 20;

/// How long past `--timeout-ms` a row is waited for, in milliseconds, unless `--grace-ms` says.
/// A cvc5 that is searching at its limit is back within this. One that is not comes back seconds
/// or minutes later, `unknown` wherever it was seen to, or never (#514): no grace is long enough
/// for it, and each second of one is a second every such row costs.
const GRACE_MS: u64 = 250;

/// How long past its time and its grace a process asked about two sources is waited for before
/// it is ended, in milliseconds: what a process takes to start, to read its plan and to end.
const ASKED_SLACK_MS: u64 = 2_000;

struct Config {
    cap_ms: Option<u64>,
    grace_ms: u64,
    dry: bool,
    opts: Options,
    smt2_dir: Option<PathBuf>,
    /// `--sources`: the path, from the plan, of the pair of sources to answer for in its place.
    sources: Option<Vec<(usize, usize)>>,
}

/// A plan to answer: the goal it is, where the job's plan lists its goals, and the JSON it was
/// read from, which a process asked about its sources is given.
struct Plan {
    goal: Option<String>,
    /// Whether the goal states an assumption and not a claim.
    assumption: bool,
    input: Input,
    json: serde_json::Value,
}

/// A path as `--sources` spells it: `0,0/1,2`.
fn path_text(path: &[(usize, usize)]) -> String {
    path.iter().map(|(i, j)| format!("{i},{j}")).collect::<Vec<_>>().join("/")
}

/// The path `--sources` spells: a step or more, and no more of them than sources are gone into.
fn path_of(text: &str) -> Option<Vec<(usize, usize)>> {
    let step = |s: &str| {
        let (i, j) = s.split_once(',')?;
        Some((i.parse().ok()?, j.parse().ok()?))
    };
    let path = text.split('/').map(step).collect::<Option<Vec<(usize, usize)>>>()?;
    (path.len() <= sqleq::opaque::MAX_DEPTH).then_some(path)
}

/// A print of a pair: the same for one pair in two processes of one build, which is all it is
/// compared across. A process of another build that found another pair at a path says another.
fn print_of(pair: &Input) -> String {
    use std::hash::{Hash, Hasher};
    let text = format!("{pair:?}");
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    format!("{:016x}-{}", h.finish(), text.len())
}

/// This driver's program, to start again: the running one itself where the system names it,
/// whatever has become of its file since, and the file it was started from elsewhere.
fn this_program() -> std::io::Result<PathBuf> {
    if cfg!(target_os = "linux") {
        return Ok(PathBuf::from("/proc/self/exe"));
    }
    std::env::current_exe()
}

/// Whether the two sources at `path` from `plan` are proved to return the same bag within `ms`,
/// asked of this driver in a process of its own: [`sqleq::cvc5::Ask`]. `sources` is the pair
/// meant, and the process must say `EQ` of that very pair. `None` where no process could be
/// started, which is no answer: the caller then asks here.
///
/// The process is waited for until its time, its grace and [`ASKED_SLACK_MS`] are up and is ended
/// then, whatever it is doing. It is given the plan on its standard input, written from a thread
/// of its own so that a process that reads nothing holds nothing up here. It stays in this
/// process's group, so that whoever ends the group ends it too.
fn ask_elsewhere(
    plan: &serde_json::Value,
    path: &[(usize, usize)],
    sources: &Input,
    ms: u64,
    opts: &Options,
    grace_ms: u64,
) -> Option<bool> {
    let (exe, text) = (this_program().ok()?, serde_json::to_vec(plan).ok()?);
    let mut cmd = Command::new(exe);
    cmd.arg("--plan=-")
        .arg(format!("--sources={}", path_text(path)))
        .arg(format!("--timeout-ms={ms}"))
        .arg(format!("--grace-ms={grace_ms}"))
        .args(opts.cvc5_options.iter().map(|(k, v)| format!("--opt={k}={v}")))
        .args((!opts.check_models).then_some("--no-check-models"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut asked = cmd.spawn().ok()?;
    let writer = asked.stdin.take().map(|mut to| std::thread::spawn(move || to.write_all(&text).is_ok()));
    let until = Instant::now() + Duration::from_millis(ms.saturating_add(grace_ms).saturating_add(ASKED_SLACK_MS));
    let ended_well = loop {
        match asked.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = asked.kill();
                let _ = asked.wait();
                break false;
            }
        }
    };
    // The process is gone, so the write has ended, in full or on a closed pipe.
    let wrote = writer.is_some_and(|w| w.join().unwrap_or(false));
    // A row of this driver with no model is short, and anything longer is not one.
    let mut said = String::new();
    let read = asked.stdout.take().is_some_and(|out| out.take(1 << 16).read_to_string(&mut said).is_ok());
    if !(ended_well && wrote && read) {
        return Some(false);
    }
    let Ok(row) = serde_json::from_str::<serde_json::Value>(&said) else { return Some(false) };
    Some(row["verdict"] == "EQ" && row["literal"].is_null() && row["sources"] == print_of(sources).as_str())
}

/// The JSON nesting depth of `text`, counted without parsing it.
fn text_depth(text: &str) -> usize {
    let (mut depth, mut deepest, mut in_string, mut escaped) = (0usize, 0usize, false, false);
    for b in text.bytes() {
        if in_string {
            match b {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'{' | b'[' => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    deepest
}

enum Done {
    Outcome(Result<Outcome, Failure>),
    Bounded(Result<Bounded, Failure>),
    Translated,
    /// Under `--sources`: the plan has no two row slices at the path.
    NoSources,
    Panic(String),
}

fn usage_error(arg: &str) -> ! {
    eprintln!("unexpected argument {arg}\n{USAGE}");
    std::process::exit(2)
}

/// Why a model is a candidate and not a database of the pair: what the plan says it lacks of
/// the statements, what it lacks of the tables the model holds rows of, or else the uninterpreted
/// symbols it also values.
fn inexact(model: &Model) -> String {
    match model.left_out.as_slice() {
        [] => "under uninterpreted symbols".to_string(),
        lacks => format!("the plan lacks {}", lacks.join("; ")),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut positional: Vec<String> = Vec::new();
    let opts = Options::default();
    let mut cfg = Config { cap_ms: None, grace_ms: GRACE_MS, dry: false, opts, smt2_dir: None, sources: None };
    let mut plan: Option<String> = None;
    let mut name: Option<String> = None;
    for a in &args {
        if let Some(v) = a.strip_prefix("--timeout-ms=") {
            cfg.cap_ms = Some(v.parse().unwrap_or_else(|_| usage_error(a)));
        } else if let Some(v) = a.strip_prefix("--grace-ms=") {
            cfg.grace_ms = v.parse().unwrap_or_else(|_| usage_error(a));
        } else if let Some(v) = a.strip_prefix("--semantics=") {
            cfg.opts.semantics = Semantics::parse(v).unwrap_or_else(|| usage_error(a));
        } else if let Some(v) = a.strip_prefix("--opt=") {
            let (k, val) = v.split_once('=').unwrap_or_else(|| usage_error(a));
            cfg.opts.cvc5_options.push((k.to_string(), val.to_string()));
        } else if let Some(v) = a.strip_prefix("--bound=") {
            cfg.opts.bound = Some(v.parse().ok().filter(|n| *n > 0).unwrap_or_else(|| usage_error(a)));
        } else if let Some(v) = a.strip_prefix("--smt2=") {
            cfg.smt2_dir = Some(PathBuf::from(v));
        } else if let Some(v) = a.strip_prefix("--sources=") {
            cfg.sources = Some(path_of(v).unwrap_or_else(|| usage_error(a)));
        } else if let Some(v) = a.strip_prefix("--plan=") {
            plan = Some(v.to_string());
        } else if let Some(v) = a.strip_prefix("--name=") {
            name = Some(v.to_string());
        } else if a == "--no-check-models" {
            cfg.opts.check_models = false;
        } else if a == "--dry-run" {
            cfg.dry = true;
        } else if a == "--plan" || a == "--name" {
            // Written with a space: the value is the next positional.
            positional.push(a.clone());
        } else if a.starts_with("--") {
            usage_error(a);
        } else {
            positional.push(a.clone());
        }
    }
    // `--plan FILE` and `--name N` with a space.
    let mut rest = Vec::new();
    let mut it = positional.into_iter();
    while let Some(p) = it.next() {
        match p.as_str() {
            "--plan" => plan = Some(it.next().unwrap_or_else(|| usage_error("--plan"))),
            "--name" => name = Some(it.next().unwrap_or_else(|| usage_error("--name"))),
            _ => rest.push(p),
        }
    }
    cfg.opts.timeout_ms = cfg.cap_ms;
    if cfg.opts.bound.is_some() && cfg.opts.semantics != Semantics::Bags {
        eprintln!("--bound finds databases under bags, SQL's own semantics, not under sets\n{USAGE}");
        return ExitCode::from(2);
    }
    if cfg.sources.is_some() {
        let alone = plan.is_some() && cfg.opts.bound.is_none() && cfg.smt2_dir.is_none() && !cfg.dry;
        if !alone || cfg.opts.semantics != Semantics::Bags {
            eprintln!("--sources takes --plan, bags, and none of --bound, --smt2 and --dry-run\n{USAGE}");
            return ExitCode::from(2);
        }
    }
    if let Some(d) = &cfg.smt2_dir {
        if let Err(e) = std::fs::create_dir_all(d) {
            eprintln!("cannot create {}: {e}", d.display());
            return ExitCode::from(2);
        }
    }

    if let Some(path) = plan {
        if !rest.is_empty() {
            usage_error(&rest[0]);
        }
        let text = match path.as_str() {
            "-" => std::io::read_to_string(std::io::stdin()),
            file => std::fs::read_to_string(file),
        };
        let text = match text {
            Ok(t) => t,
            Err(e) => {
                eprintln!("cannot read {path}: {e}");
                return ExitCode::from(2);
            }
        };
        let name = name.unwrap_or_else(|| {
            let stem = Path::new(&path).file_stem().filter(|_| path != "-");
            stem.map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "plan".into())
        });
        // Read as a job's plan is, at any depth a plan may have: a process asked about the sources
        // of a job's plan is given that plan here.
        let ir = if text_depth(&text) > ir::MAX_DEPTH + ir::GOAL_NESTING {
            None
        } else {
            let mut de = serde_json::Deserializer::from_str(&text);
            de.disable_recursion_limit();
            let read: Result<serde_json::Value, _> = serde::de::Deserialize::deserialize(&mut de);
            match read.and_then(|v| de.end().map(|()| v)) {
                Ok(v) => Some(v),
                Err(e) => {
                    eprintln!("{path} is not an Input JSON: {e}");
                    return ExitCode::from(2);
                }
            }
        };
        let (mut row, hung) = match ir {
            Some(ir) => run(name.clone(), serde_json::json!({ "name": name, "ir": ir }), &cfg),
            None => (too_deep(name, cfg.opts.semantics), false),
        };
        if cfg.sources.is_some() {
            // Whoever asked has no use for a model of two sources, and reads a short row.
            (row.model, row.counterexample) = (None, None);
        }
        println!("{}", serde_json::to_string_pretty(&row).expect("a result row always serializes"));
        return if hung { ExitCode::from(3) } else { ExitCode::SUCCESS };
    }

    if rest.len() != 2 {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    let jobs = match std::fs::File::open(&rest[0]) {
        Ok(f) => std::io::BufReader::new(f),
        Err(e) => {
            eprintln!("cannot read {}: {e}", rest[0]);
            return ExitCode::from(2);
        }
    };
    let mut out = match std::fs::OpenOptions::new().create(true).append(true).open(&rest[1]) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("cannot write {}: {e}", rest[1]);
            return ExitCode::from(2);
        }
    };
    for line in jobs.lines() {
        let line = match line {
            Ok(l) => l,
            Err(e) => {
                eprintln!("cannot read {}: {e}", rest[0]);
                return ExitCode::from(2);
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        // The job adds a level to its plan's, and a plan that lists its goals holds each goal's
        // plan a few levels down. Every plan is measured by itself when it is read.
        if text_depth(&line) > ir::MAX_DEPTH + 1 + ir::GOAL_NESTING {
            let row = match serde_json::from_str::<Header>(&line) {
                Ok(h) => too_deep(h.name.unwrap_or_else(|| "?".to_string()), cfg.opts.semantics),
                Err(e) => {
                    eprintln!("malformed job line in {}: {e}", rest[0]);
                    return ExitCode::from(2);
                }
            };
            if write_row(&mut out, &row).is_err() {
                eprintln!("cannot write {}", rest[1]);
                return ExitCode::from(2);
            }
            continue;
        }
        let mut de = serde_json::Deserializer::from_str(&line);
        de.disable_recursion_limit();
        let job: serde_json::Value = match serde::de::Deserialize::deserialize(&mut de) {
            Ok(j) => j,
            Err(e) => {
                eprintln!("malformed job line in {}: {e}", rest[0]);
                return ExitCode::from(2);
            }
        };
        let name = job.get("name").and_then(|n| n.as_str()).unwrap_or("?").to_string();
        let (row, hung) = run(name, job, &cfg);
        if write_row(&mut out, &row).is_err() {
            eprintln!("cannot write {}", rest[1]);
            return ExitCode::from(2);
        }
        if hung {
            eprintln!("driver: {} did not stop at its time limit; exiting so the harness resumes on a fresh process", row.name);
            return ExitCode::from(3);
        }
    }
    ExitCode::SUCCESS
}

fn write_row(out: &mut std::fs::File, row: &Row) -> std::io::Result<()> {
    let text = serde_json::to_string(row).expect("a result row always serializes");
    writeln!(out, "{text}").and_then(|_| out.flush())?;
    eprintln!(
        "{} {} {}ms{}{}",
        row.name,
        row.verdict,
        row.ms,
        row.refused.as_deref().map(|r| format!(" refused={r}")).unwrap_or_default(),
        row.counterexample.as_deref().map(|c| format!(" {c}")).unwrap_or_default()
    );
    Ok(())
}

fn blank(name: String, verdict: &'static str, sem: Semantics) -> Row {
    Row {
        name,
        verdict,
        ms: 0,
        killed: false,
        semantics: sem.name(),
        literal: None,
        refused: None,
        error: None,
        unknown: None,
        incomparable: None,
        model: None,
        model_exact: None,
        model_inexact: None,
        counterexample: None,
        dialect: None,
        binding: None,
        bound: None,
        goal: None,
        sources: None,
    }
}

fn too_deep(name: String, sem: Semantics) -> Row {
    let mut row = blank(name, "NOTRANS", sem);
    row.refused = Some(ir::TranslateError::TooDeep.to_string());
    row
}

/// One job: tier 0 on the raw JSON, then the encoding and cvc5 on a thread of its own, waited for
/// up to the cap plus the grace period. Returns the row and whether the row hung: cvc5 was still
/// running then, on a thread nothing can stop, so the caller ends the process.
fn run(name: String, job: serde_json::Value, cfg: &Config) -> (Row, bool) {
    let t0 = Instant::now();
    let sem = cfg.opts.semantics;
    let mut row = blank(name.clone(), "ERROR", sem);
    let ir = job.get("ir").cloned().unwrap_or(serde_json::Value::Null);
    if ir.is_null() {
        row.verdict = "NOIR";
        row.refused = job.get("refusal").and_then(|r| r.as_str()).map(str::to_string).or(Some("no plan".into()));
        row.ms = t0.elapsed().as_millis();
        return (row, false);
    }
    // Before tier 0: under a dialect this build does not know, nothing is said, not even that two
    // identical plans are equal.
    match ir::dialect(&ir) {
        Ok(d) => row.dialect = d.pick(sqleq::ByDialect { postgres: None, mysql: Some(d.name()), sqlite: Some(d.name()) }),
        Err(e) => {
            row.verdict = "NOTRANS";
            row.refused = Some(e.to_string());
            row.ms = t0.elapsed().as_millis();
            return (row, false);
        }
    }
    // Likewise under a binding this build does not know: what `EQ` would say of the pair is not
    // known. One it knows is echoed on the row.
    match ir::binding(&ir) {
        Ok(b) => row.binding = b.name(),
        Err(e) => {
            row.verdict = "NOTRANS";
            row.refused = Some(e.to_string());
            row.ms = t0.elapsed().as_millis();
            return (row, false);
        }
    }
    // The plans to answer: each goal's where the plan lists its pair's goals, under the goal's
    // name, and otherwise the plan itself. A list this build does not read in full leaves the
    // pair unanswered: a pair is proved by every goal or by none.
    // Each with whether it states an assumption; those come first, so that a claim is asked about
    // once it is known whether they hold.
    let listed: Vec<(Option<String>, bool, serde_json::Value)> = match ir::goals(&ir) {
        // Sources are those of one plan: the goal's own is what a process asked about them is given.
        Ok(Some(_)) if cfg.sources.is_some() => {
            row.verdict = "NOTRANS";
            row.refused = Some("sources:the plan lists goals".into());
            row.ms = t0.elapsed().as_millis();
            return (row, false);
        }
        Ok(Some(goals)) => {
            let mut listed: Vec<_> =
                goals.into_iter().map(|g| (Some(g.name), g.role == ir::Role::Assumption, g.plan)).collect();
            listed.sort_by_key(|(_, assumption, _)| !assumption);
            listed
        }
        Ok(None) => vec![(None, false, ir)],
        Err(e) => {
            row.verdict = "NOTRANS";
            row.refused = Some(e.to_string());
            row.ms = t0.elapsed().as_millis();
            return (row, false);
        }
    };
    // Tier 0 is about the plan's own two trees. Under `--sources` the row is not about them.
    let own = cfg.sources.is_none();
    if own && listed.iter().all(|(_, _, plan)| identical_sides(plan)) {
        row.verdict = "EQ";
        row.literal = Some(true);
        row.ms = t0.elapsed().as_millis();
        return (row, false);
    }
    // A goal whose two trees are identical is equal by tier 0, and cvc5 is not asked about it.
    let mut plans: Vec<Plan> = Vec::new();
    for (goal, assumption, plan) in listed.into_iter().filter(|(_, _, plan)| !own || !identical_sides(plan)) {
        match Input::parse(&plan) {
            Ok(input) => plans.push(Plan { goal, assumption, input, json: plan }),
            Err(e) => {
                row.verdict = "NOTRANS";
                row.refused = Some(e.to_string());
                row.goal = goal;
                row.ms = t0.elapsed().as_millis();
                return (row, false);
            }
        }
    }
    let (tx, rx) = mpsc::channel();
    // The largest size a bounded search has ruled out, for a row the search does not come back on.
    let reached = Arc::new(AtomicI64::new(-1));
    let ruled_out = Arc::clone(&reached);
    let opts = cfg.opts.clone();
    let dry = cfg.dry;
    let smt2_dir = cfg.smt2_dir.clone();
    let stem = slug(&name);
    let path = cfg.sources.clone().unwrap_or_default();
    let grace_ms = cfg.grace_ms;
    let worker = std::thread::Builder::new().stack_size(WORKER_STACK).spawn(move || {
        let done = panic::catch_unwind(AssertUnwindSafe(|| {
            let mut plans = plans;
            // Under `--sources` the pair to answer for is the one at the path from the plan, and
            // its print is the row's. Found here, on the stack a plan's depth needs.
            let mut print = None;
            if !path.is_empty() {
                let Some(found) = plans.first().and_then(|p| sources_at(&p.input, &opts, &path)) else {
                    return (Done::NoSources, None, None, None);
                };
                print = Some(print_of(&found));
                plans[0].input = found;
            }
            let ruled_out = |k: u32| ruled_out.store(i64::from(k), Ordering::Relaxed);
            let (done, goal, candidate) =
                answer(&plans, &opts, dry, smt2_dir.as_deref(), &stem, &path, grace_ms, &ruled_out);
            (done, goal, candidate, print)
        }));
        let done = done.unwrap_or_else(|p| {
            let msg = p
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_else(|| "panic".into());
            (Done::Panic(msg), None, None, None)
        });
        let _ = tx.send(done);
    });
    if let Err(e) = worker {
        row.error = Some(format!("cannot start a worker thread: {e}"));
        row.ms = t0.elapsed().as_millis();
        return (row, false);
    }
    let budget = cfg.cap_ms.map(|c| Duration::from_millis(c + cfg.grace_ms));
    let got = match budget {
        None => rx.recv().ok(),
        Some(b) => rx.recv_timeout(b).ok(),
    };
    row.ms = t0.elapsed().as_millis();
    let Some((done, goal, candidate, print)) = got else {
        row.verdict = "HANG";
        row.killed = true;
        row.bound = u32::try_from(reached.load(Ordering::Relaxed)).ok();
        return (row, true);
    };
    row.goal = goal;
    row.sources = print;
    row.killed = cfg.cap_ms.is_some_and(|c| row.ms > u128::from(c));
    match done {
        Done::Translated => row.verdict = "TRANSLATED",
        Done::NoSources => {
            row.verdict = "NOTRANS";
            let path = path_text(cfg.sources.as_deref().unwrap_or(&[]));
            row.refused = Some(format!("sources:no two row slices at {path}"));
        }
        Done::Panic(msg) => row.error = Some(msg),
        Done::Outcome(Err(Failure::Refused(r))) => {
            row.verdict = "NOTRANS";
            row.refused = Some(r.to_string());
        }
        Done::Outcome(Err(Failure::Cvc5(e))) => row.error = Some(e),
        Done::Outcome(Ok(Outcome::Equivalent)) => row.verdict = "EQ",
        Done::Outcome(Ok(Outcome::Unknown(why))) => {
            row.verdict = "UNKNOWN";
            row.unknown = Some(why);
        }
        Done::Outcome(Ok(Outcome::Different { model, exact })) => {
            // A model under an assumption nothing proved is a candidate whatever else it is.
            let exact = exact && candidate.is_none();
            row.verdict = "NEQ";
            row.counterexample = Some(model.summary());
            row.model_inexact = (!exact).then(|| candidate.clone().unwrap_or_else(|| inexact(&model)));
            row.model = Some(model);
            row.model_exact = Some(exact);
        }
        Done::Outcome(Ok(Outcome::Incomparable(note))) | Done::Bounded(Ok(Bounded::Incomparable(note))) => {
            row.verdict = "NEQ";
            row.incomparable = Some(note);
        }
        Done::Bounded(Err(Failure::Refused(r))) => {
            row.verdict = "NOTRANS";
            row.refused = Some(r.to_string());
        }
        Done::Bounded(Err(Failure::Cvc5(e))) => row.error = Some(e),
        Done::Bounded(Ok(Bounded::Different { model, exact, rows })) => {
            // A model under an assumption nothing proved is a candidate whatever else it is.
            let exact = exact && candidate.is_none();
            row.verdict = "NEQ";
            row.counterexample = Some(model.summary());
            row.model_inexact = (!exact).then(|| candidate.clone().unwrap_or_else(|| inexact(&model)));
            row.model = Some(model);
            row.model_exact = Some(exact);
            row.bound = Some(rows);
        }
        Done::Bounded(Ok(Bounded::NoModel { rows })) => {
            row.verdict = "BOUNDED";
            row.bound = Some(rows);
        }
        Done::Bounded(Ok(Bounded::Unknown { why, checked })) => {
            row.verdict = "UNKNOWN";
            row.unknown = Some(why);
            row.bound = checked;
        }
        // Out of time wherever the clock stopped, on the cap or just short of it.
        Done::Bounded(Ok(Bounded::Timeout { checked })) => {
            row.verdict = "UNKNOWN";
            row.unknown = Some("TIMEOUT".into());
            row.bound = checked;
            row.killed = true;
        }
    }
    (row, false)
}

/// The answer to a job's plans, and the goal it is about where it is about one: the plan itself
/// under no name, or each goal of a plan that lists its pair's goals.
///
/// The plan's two queries are equivalent where every goal's are, so every goal is asked. A
/// database that tells one goal's two queries apart tells the plan's apart, and the first such
/// answer is returned at once. A goal that gets no answer (an `unknown`, a refusal, a cvc5 error) is kept while the
/// goals after it are asked, for one of them may still have a model, and is the answer if none
/// has. Each goal is given an even part of the time left when it starts, so that one goal that
/// runs out its time leaves the others theirs; a job of one plan is given `opts` as they are.
///
/// Under `--bound`, what is said of sizes is what holds of every goal: no model within `rows`
/// where none has one, and the sizes ruled out where one stopped short. `ruled_out` hears of a
/// size as it is ruled out, for a job of one plan only: with several, a size is ruled out for the
/// pair only once it is for every goal.
///
/// The sources of two row slices of a plan are asked about in a process of their own
/// ([`ask_elsewhere`]). `path` is where the one plan answered is from the plan the job gave,
/// under `--sources`, and is empty otherwise; `grace_ms` is the grace such a process is given.
#[allow(clippy::too_many_arguments)]
fn answer(
    plans: &[Plan],
    opts: &Options,
    dry: bool,
    smt2_dir: Option<&Path>,
    stem: &str,
    path: &[(usize, usize)],
    grace_ms: u64,
    ruled_out: &dyn Fn(u32),
) -> (Done, Option<String>, Option<String>) {
    let started = Instant::now();
    let single = plans.len() == 1;
    // The first goal that got no answer.
    let mut open: Option<(Done, Option<String>)> = None;
    // The first assumption that was not proved, by name.
    let mut unproved: Option<String> = None;
    // Under `--bound`, the size each goal ruled out every database up to, where it did.
    let mut sizes: Vec<Option<u32>> = Vec::new();
    for (k, Plan { goal, assumption, input, json }) in plans.iter().enumerate() {
        let mut opts = opts.clone();
        if let (Some(cap), false) = (opts.timeout_ms, single) {
            let left = cap.saturating_sub(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX));
            opts.timeout_ms = Some((left / (plans.len() - k) as u64).max(1));
        }
        if let Some(dir) = smt2_dir {
            let file = match goal {
                Some(goal) => format!("{stem}.{}.smt2", slug(goal)),
                None => format!("{stem}.smt2"),
            };
            let p = dir.join(file);
            match smt2(input, &opts) {
                Ok(text) => {
                    if let Err(e) = std::fs::write(&p, text) {
                        eprintln!("cannot write {}: {e}", p.display());
                    }
                }
                Err(Failure::Refused(_)) => {}
                Err(Failure::Cvc5(e)) => eprintln!("{}: {e}", p.display()),
            }
        }
        let done = if dry {
            match smt2(input, &opts) {
                Ok(_) => continue,
                Err(e) => Done::Outcome(Err(e)),
            }
        } else if opts.bound.is_some() {
            Done::Bounded(check_bounded_with(input, &opts, &|size| {
                if single {
                    ruled_out(size)
                }
            }))
        } else {
            let ask = |below: &[(usize, usize)], sources: &Input, ms: u64| {
                ask_elsewhere(json, below, sources, ms, &opts, grace_ms).unwrap_or_else(|| {
                    // No process to ask: the two are asked about here, as the library asks, under
                    // a limit that is cvc5's to keep.
                    eprintln!("driver: no process could be started to ask about sources; asking in this one");
                    let within = Options { timeout_ms: Some(ms), ..opts.clone() };
                    matches!(check_asking(sources, &within, below, None), Ok(Outcome::Equivalent))
                })
            };
            Done::Outcome(check_asking(input, &opts, path, Some(&ask)))
        };
        let name = || goal.clone().unwrap_or_default();
        if *assumption && !matches!(done, Done::Outcome(Ok(Outcome::Equivalent))) {
            unproved.get_or_insert_with(name);
        }
        match done {
            Done::Outcome(Ok(Outcome::Equivalent)) => {}
            Done::Bounded(Ok(Bounded::NoModel { rows })) => sizes.push(Some(rows)),
            Done::Outcome(Ok(Outcome::Different { .. } | Outcome::Incomparable(_)))
            | Done::Bounded(Ok(Bounded::Different { .. } | Bounded::Incomparable(_))) => {
                let candidate = match (&unproved, *assumption) {
                    (_, true) => {
                        Some(format!("of the assumption {}, where the pair's statements need not differ", name()))
                    }
                    (Some(a), false) => {
                        Some(format!("under the assumption {a}, which is not proved and the model need not meet"))
                    }
                    (None, false) => None,
                };
                return (done, goal.clone(), candidate);
            }
            other => {
                sizes.push(match &other {
                    Done::Bounded(Ok(Bounded::Unknown { checked, .. } | Bounded::Timeout { checked })) => *checked,
                    _ => None,
                });
                open.get_or_insert((other, goal.clone()));
            }
        }
    }
    // What every goal ruled out: the least of them, and nothing where one ruled out nothing.
    let every = sizes.iter().copied().collect::<Option<Vec<u32>>>().and_then(|all| all.into_iter().min());
    let (done, goal) = match open {
        Some((Done::Bounded(Ok(Bounded::Unknown { why, .. })), goal)) => {
            (Done::Bounded(Ok(Bounded::Unknown { why, checked: every })), goal)
        }
        Some((Done::Bounded(Ok(Bounded::Timeout { .. })), goal)) => {
            (Done::Bounded(Ok(Bounded::Timeout { checked: every })), goal)
        }
        Some(open) => open,
        None if dry => (Done::Translated, None),
        None => match (opts.bound, every) {
            (Some(_), Some(rows)) => (Done::Bounded(Ok(Bounded::NoModel { rows })), None),
            _ => (Done::Outcome(Ok(Outcome::Equivalent)), None),
        },
    };
    (done, goal, None)
}

/// A case name as a file name.
fn slug(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '_' }).collect();
    if s.is_empty() { "case".into() } else { s }
}
