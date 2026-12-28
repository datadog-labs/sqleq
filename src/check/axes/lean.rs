// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The Lean axis.
//!
//! sqleq-lean decides one class the frontend refuses outright, `INSERT … VALUES` against
//! `INSERT … SELECT * FROM unnest(…)`, under the gather rule (see docs/LEAN.md). It parses the pair
//! file itself, so it runs over every `.sql` case regardless of what the frontend made of it, and
//! like a second opinion it never moves the exit code outside `--expect pinned`.
//!
//! It reads PostgreSQL. A pair written in another dialect is not handed to it, and its answer there
//! is `unsupported` ([`unsupported_dialect`]): what it would prove is the pair as PostgreSQL reads it.

use std::path::Path;
use std::time::Instant;

use serde::Serialize;
use serde_json::Value;

use crate::ByDialect;
use crate::check::case::Case;
use crate::check::util::tail;

pub const LEAN_ORDER: [&str; 11] = [
    "proved-gather",
    "no-witness",
    "proved-gather-generated",
    "no-witness-generated",
    "proved-gather-computed",
    "no-witness-computed",
    "unsupported",
    "invalid-sql",
    "error",
    "timeout",
    "missing",
];
pub const LEAN_PROVED: [&str; 3] = ["proved-gather", "proved-gather-generated", "proved-gather-computed"];

/// Why there is no Lean answer on a pair written in `dialect`. The words of this axis, which does
/// not ask sqleq-lean about such a pair, and of sqleq-lean itself, which is handed a pair file
/// with a `-- dialect:` header by whoever runs it: one function, so the two say one thing.
pub fn reads_postgres_only(dialect: &str) -> String {
    format!("sqleq-lean reads PostgreSQL, and the pair is written in {dialect}")
}

/// The Lean axis's answer on a pair that is not written in PostgreSQL, without asking sqleq-lean.
pub fn unsupported_dialect(x: &mut Case) {
    x.l_verdict = Some("unsupported".into());
    x.l_reason = reads_postgres_only(x.dialect.name());
}

/// One record of sqleq-lean's JSON, onto its case.
pub fn attach(x: &mut Case, rec: &Value) {
    let text = |k: &str| rec.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    x.l_verdict = rec.get("verdict").and_then(Value::as_str).map(str::to_string);
    x.l_reason = text("reason");
    x.l_shape = text("shape");
    x.l_ms = rec.get("ms").cloned();
    x.l_raw = Some(rec.clone());
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Stats {
    pub rows: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wall_s: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed: Option<String>,
}

/// Run sqleq-lean over every case with a pair and attach its verdicts in place. Pair files are
/// handed over by path; corpus rows as the corpus and their names, which sqleq-lean reads with the
/// same reader and keys its records by.
pub fn run_lean(
    cases: &mut [Case],
    lean_bin: &str,
    jobs: usize,
    timeout_s: f64,
    keep_dir: Option<&Path>,
    replay_plan: Option<&Path>,
) -> Stats {
    let pairs: Vec<usize> = (0..cases.len()).filter(|&i| cases[i].row.is_none() && cases[i].is_sql()).collect();
    let lean_reads = |i: &usize| cases[*i].dialect.pick(ByDialect { postgres: true, mysql: false, sqlite: false });
    let (files, other): (Vec<usize>, Vec<usize>) = pairs.into_iter().partition(lean_reads);
    for i in other {
        unsupported_dialect(&mut cases[i]);
    }
    let rows: Vec<usize> = (0..cases.len()).filter(|&i| cases[i].row.is_some()).collect();
    let mut stats = Stats::default();
    for group in [files, rows] {
        if group.is_empty() {
            continue;
        }
        let s = run_group(cases, &group, lean_bin, jobs, timeout_s, keep_dir, replay_plan);
        stats.rows += s.rows;
        stats.wall_s = Some(stats.wall_s.unwrap_or(0.0) + s.wall_s.unwrap_or(0.0));
        stats.failed = stats.failed.or(s.failed);
    }
    stats
}

fn run_group(
    cases: &mut [Case],
    todo: &[usize],
    lean_bin: &str,
    jobs: usize,
    timeout_s: f64,
    keep_dir: Option<&Path>,
    replay_plan: Option<&Path>,
) -> Stats {
    let rows = cases[todo[0]].row.is_some();
    let Ok(tmp) = crate::check::util::TempDir::new("sqleq-lean-") else {
        for &i in todo {
            (cases[i].l_verdict, cases[i].l_reason) = (Some("missing".into()), "no temporary directory".into());
        }
        return Stats { rows: todo.len(), ..Stats::default() };
    };
    let out = tmp.path().join("lean.json");
    let mut argv: Vec<String> = vec![
        lean_bin.into(),
        "--full-names".into(),
        "--json".into(),
        out.to_string_lossy().into_owned(),
        "--jobs".into(),
        jobs.max(1).to_string(),
        "--timeout".into(),
        ((timeout_s * 10.0) as i64).max(60).to_string(),
    ];
    if let Some(k) = keep_dir {
        let k = k.canonicalize().unwrap_or_else(|_| crate::check::util::abspath(k)).join("lean");
        argv.extend(["--keep".into(), k.to_string_lossy().into_owned()]);
    }
    if let Some(p) = replay_plan {
        argv.extend(["--replay-plan".into(), p.to_string_lossy().into_owned()]);
    }
    if rows {
        let names = tmp.path().join("names.txt");
        let list: String = todo.iter().map(|&i| format!("{}\n", cases[i].name)).collect();
        if let Err(e) = std::fs::write(&names, list) {
            for &i in todo {
                (cases[i].l_verdict, cases[i].l_reason) = (Some("missing".into()), format!("cannot write names: {e}"));
            }
            return Stats { rows: todo.len(), ..Stats::default() };
        }
        argv.extend([
            "--csv".into(),
            cases[todo[0]].path.clone(),
            "--names".into(),
            names.to_string_lossy().into_owned(),
        ]);
    } else {
        // Every pair file handed over is one this run reads as PostgreSQL ([`run_lean`]). One whose
        // header names a dialect there is no reading of is here by `--other-dialects-as postgres`,
        // and sqleq-lean, which reads that header too, is told the same.
        argv.extend(["--other-dialects-as".into(), crate::Dialect::Postgres.name().into()]);
        argv.extend(todo.iter().map(|&i| cases[i].path.clone()));
    }
    let t0 = Instant::now();
    let r = crate::check::proc::run(&argv, None, &[], None);
    let wall = t0.elapsed().as_secs_f64();
    let got = std::fs::read_to_string(&out).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
    let Some(got) = got else {
        let why = tail(&r.err);
        for &i in todo {
            cases[i].l_verdict = Some("missing".into());
            cases[i].l_reason = if why.is_empty() { "no output".into() } else { why.clone() };
        }
        return Stats { rows: todo.len(), wall_s: Some(wall), failed: Some(why) };
    };
    for &i in todo {
        let key = if rows { cases[i].name.clone() } else { cases[i].path.clone() };
        match got.get(&key) {
            Some(rec) => attach(&mut cases[i], rec),
            None => (cases[i].l_verdict, cases[i].l_reason) = (Some("missing".into()), "no record".into()),
        }
    }
    Stats { rows: todo.len(), wall_s: Some(wall), failed: None }
}
