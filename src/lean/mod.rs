// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! Translate `INSERT` equivalence pairs into Lean 4 and check them with the Lean kernel.
//!
//! The Lean side lives in the repository's `lean/` package. This crate parses a pair with the
//! frontend's own parser ([`crate::internals::parse_pair`]), recognises the shapes the
//! Lean checker decides ([`recognize`], [`translate`](mod@translate)), emits one `.lean` file per
//! batch of pairs ([`emit`]), and runs `lake env lean` on it ([`run`]).
//!
//! What a proof here means is stated in `lean/Sqleq/Check.lean` (`EquivGather`, and
//! `EquivGatherGen` for pairs with generated or computed cells) and in `docs/LEAN.md`.

pub mod emit;
pub mod idents;
pub mod recognize;
pub mod run;
pub mod schema;
pub mod translate;

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use serde_json::{json, Value};
use sqlparser::ast::Statement;

use recognize::Refusal;
use schema::Schema;
use translate::{translate, LeanPair};

/// The kernel proved `EquivGather`, and the `VALUES` side's canonical run succeeds (see
/// `Sqleq.Witness`). The credited verdict.
pub const PROVED: &str = "proved-gather";

/// The kernel proved `EquivGather`, but no witness shows the `VALUES` side can succeed, so the proof
/// may be vacuous (both sides always error). Not credited.
pub const NO_WITNESS: &str = "no-witness";

/// The kernel proved `EquivGatherGen`, the weaker claim for a `VALUES` side with generated cells
/// (B reproduces A given A's generated values), and the canonical run succeeds.
pub const PROVED_GENERATED: &str = "proved-gather-generated";

/// The kernel proved `EquivGatherGen`, but no witness shows the `VALUES` side can succeed.
pub const NO_WITNESS_GENERATED: &str = "no-witness-generated";

/// The kernel proved `EquivGatherGen` of a pair whose `VALUES` side has cells that compute their
/// value (B reproduces A given what A's cells computed), and the canonical run succeeds. Weaker
/// than [`PROVED_GENERATED`]: such a cell reads parameters B never receives, and may read the
/// database.
pub const PROVED_COMPUTED: &str = "proved-gather-computed";

/// The kernel proved that, but no witness shows the `VALUES` side can succeed.
pub const NO_WITNESS_COMPUTED: &str = "no-witness-computed";

/// The `computed` field of a record: what the pair's computed cells are.
fn computed_json(c: &translate::CompSummary) -> Value {
    json!({
        "columns": c.columns,
        "cells": c.cells,
        "parameters": c.parameters,
        "subquery": c.subquery,
        "clock": c.clock,
        "mixed": c.mixed,
    })
}

/// The claim a translated pair is checked under.
fn claim_of(p: &LeanPair) -> &'static str {
    if p.computed.is_some() {
        "gather-computed"
    } else if p.generated.is_some() {
        "gather-generated"
    } else {
        "gather"
    }
}

/// The `generated` field of a record: what the pair's generated cells are.
fn generated_json(g: &translate::GenSummary) -> Value {
    json!({
        "funcs": g.funcs,
        "columns": g.columns,
        "mixed": g.mixed,
        "sequence": g.sequence,
        "constant_default": g.constant_default,
    })
}

/// One pair's input, already parsed, and as the original text for the Postgres replay.
pub struct Case {
    pub name: String,
    pub pair: Result<(Statement, Statement), Refusal>,
    pub schema: Schema,
    /// The DDL as statements of original text.
    pub ddl: Vec<String>,
    /// The two statements as the input writes them, in input order.
    pub sql: (String, String),
}

impl Case {
    /// A pair file that is not read, for `why`: one its `-- dialect:` header says is written for
    /// another database than PostgreSQL. Its record is `unsupported`, and nothing of its text is
    /// parsed: the parser here is PostgreSQL's, and what it made of the file would be no fact
    /// about the pair.
    pub fn unread(name: String, why: String) -> Case {
        Case {
            name,
            pair: Err(Refusal::Unsupported(why)),
            schema: Schema::default(),
            ddl: Vec::new(),
            sql: (String::new(), String::new()),
        }
    }

    /// A pair file: optional DDL, then exactly two statements, which are the pair.
    pub fn from_file(name: String, text: &str) -> Case {
        let mut parts = crate::pgddl::split_ddl(text);
        let sql = match (parts.pop(), parts.pop()) {
            (Some(b), Some(a)) => (a, b),
            _ => (String::new(), String::new()),
        };
        match crate::internals::parse_pair(text) {
            Err(e) => Case {
                name,
                pair: Err(Refusal::Unsupported(format!("parse: {e}"))),
                schema: Schema::default(),
                ddl: parts,
                sql,
            },
            Ok(mut st) => {
                // Without what a `ROLLBACK` undid, as the frontend's catalog is read.
                let ddl: Vec<crate::catalog::Ddl> = st.iter().map(crate::catalog::Ddl::Parsed).collect();
                let (kept, unfollowed) = crate::catalog::in_effect(&ddl);
                // A DDL the frontend's catalog refuses whole (one that drops, renames or moves what
                // it declared, among others) is not read here either.
                let refused = crate::catalog::build(&ddl).unsupported;
                let mut schema = Schema::from_statements(kept.into_iter().map(|i| (&st[i], false)));
                if unfollowed {
                    schema.unread_all();
                }
                let pair = if let Some(why) = refused {
                    Err(Refusal::Unsupported(why))
                } else if st.len() < 2 {
                    Err(Refusal::Unsupported("expected two statements".into()))
                } else {
                    let b = st.pop().unwrap();
                    let a = st.pop().unwrap();
                    Ok((a, b))
                };
                Case { name, pair, schema, ddl: parts, sql }
            }
        }
    }

    /// A corpus row: each side is one statement, and the DDL comes separately.
    pub fn from_row(name: String, a: &str, b: &str, ddl: Option<&str>) -> Case {
        let one = |s: &str| -> Result<Statement, Refusal> {
            let mut v = crate::internals::parse_pair(s)
                .map_err(|e| Refusal::Unsupported(format!("parse: {e}")))?;
            if v.len() != 1 {
                return Err(Refusal::Unsupported("a side is not exactly one statement".into()));
            }
            Ok(v.remove(0))
        };
        // A DDL the frontend's catalog refuses whole is not read here either.
        let pair = match ddl.and_then(crate::pgddl::unsupported) {
            Some(why) => Err(Refusal::Unsupported(why)),
            None => one(a).and_then(|x| one(b).map(|y| (x, y))),
        };
        Case {
            name,
            pair,
            schema: ddl.map(Schema::from_ddl).unwrap_or_default(),
            ddl: ddl.map(crate::pgddl::split_ddl).unwrap_or_default(),
            sql: (a.trim().trim_end_matches(';').to_string(), b.trim().trim_end_matches(';').to_string()),
        }
    }
}

/// What the Postgres replay needs for one checked pair: the DDL, both statements as written, the
/// `VALUES` rows (so it can build the canonical and gather bindings), and each table column's type
/// and default as the DDL writes them.
pub fn replay_plan(case: &Case, p: &LeanPair) -> Value {
    let rows: Vec<Vec<Value>> = match &p.a.src {
        translate::LSource::Values(rows) => rows
            .iter()
            .map(|r| {
                r.iter()
                    .map(|c| match c {
                        translate::LCell::P(n) | translate::LCell::Pc(n, _) => json!(n),
                        translate::LCell::Null => Value::Null,
                        translate::LCell::Gen(k) => json!({"gen": match k {
                            recognize::GenKind::Default => "default",
                            recognize::GenKind::Fresh => "fresh",
                            recognize::GenKind::Once => "once",
                        }}),
                        // The replay binds `$n` to a sequence of its own, as the witness assumes.
                        translate::LCell::SeqP(n) => json!({"gen": "fresh", "seq_param": n}),
                        // The replay asks Postgres what each of these parameters is typed as.
                        translate::LCell::Comp(ps) => json!({"gen": "computed", "params": ps}),
                    })
                    .collect()
            })
            .collect(),
        translate::LSource::Unnest(_) => Vec::new(),
    };
    let (values_sql, unnest_sql) =
        if p.flipped { (&case.sql.1, &case.sql.0) } else { (&case.sql.0, &case.sql.1) };
    let mut plan = json!({
        "ddl": case.ddl,
        "values_sql": values_sql,
        "unnest_sql": unnest_sql,
        "target": p.replay.target_sql,
        "insert": p.replay.insert,
        "rows": rows,
        "columns": p.replay.columns.iter().map(|(n, t, d, listed)| json!({
            "name": n, "type": t, "default": d, "listed": listed,
        })).collect::<Vec<_>>(),
    });
    if !p.replay.widened.is_empty() {
        plan["widened"] = json!(p.replay.widened);
    }
    if p.generated.is_some() || p.computed.is_some() {
        plan["values_clause"] = json!(p.replay.values_text);
    }
    if let Some(g) = &p.generated {
        plan["generated"] = generated_json(g);
    }
    if let Some(c) = &p.computed {
        plan["computed"] = computed_json(c);
    }
    plan
}

/// Translate every case without running Lean: each record is the refusal, or `translated` with the
/// claim the pair would be checked under. For sizing what the translator admits and refuses.
pub fn translate_only(cases: &[Case]) -> Vec<(String, Value)> {
    cases
        .iter()
        .map(|c| {
            let rec = match c.pair.as_ref().map_err(Clone::clone).and_then(|(a, b)| translate(a, b, &c.schema)) {
                Err(r) => json!({"verdict": r.verdict(), "reason": r.reason()}),
                Ok(p) => {
                    let mut v = json!({
                        "verdict": "translated",
                        "claim": claim_of(&p),
                        "shape": p.shape.name(),
                    });
                    if let Some(g) = &p.generated {
                        v["generated"] = generated_json(g);
                    }
                    if let Some(c) = &p.computed {
                        v["computed"] = computed_json(c);
                    }
                    if let translate::Witness::Skip(r) = &p.witness {
                        v["witness_skipped"] = json!(r);
                    }
                    v
                }
            };
            (c.name.clone(), rec)
        })
        .collect()
}

/// Pairs with more `VALUES` rows than this are checked one per file.
const LARGE_ROWS: usize = 100;

/// Run Lean on each file, `jobs` at a time. `None` for a file that timed out.
fn run_files(lean: &run::Lean, files: &[std::path::PathBuf], jobs: usize) -> Result<Vec<Option<String>>, String> {
    let out: Mutex<Vec<Option<String>>> = Mutex::new(vec![None; files.len()]);
    let next = AtomicUsize::new(0);
    let failure: Mutex<Option<String>> = Mutex::new(None);
    std::thread::scope(|s| {
        for _ in 0..jobs.max(1) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                let Some(f) = files.get(i) else { break };
                match lean.check(f) {
                    Ok(o) => out.lock().unwrap()[i] = o,
                    Err(e) => {
                        *failure.lock().unwrap() = Some(e);
                        break;
                    }
                }
            });
        }
    });
    match failure.into_inner().unwrap() {
        Some(e) => Err(e),
        None => Ok(out.into_inner().unwrap()),
    }
}

/// Words for a failed canonical run, from `Sqleq.WResult`'s printed form.
fn explain(p: &LeanPair, w: &str) -> String {
    let mut it = w.split_whitespace();
    let tag = it.next().unwrap_or("");
    let arg: Option<usize> = it.next().and_then(|n| n.parse().ok());
    let col = |i: Option<usize>| i.and_then(|i| p.col_names.get(i)).cloned().unwrap_or_else(|| "?".into());
    let uniq = |i: Option<usize>| i.and_then(|i| p.unique_names.get(i)).cloned().unwrap_or_else(|| "?".into());
    let why = match tag {
        "notNull" => format!("column {} is NOT NULL and gets NULL", col(arg)),
        "unique" => format!("two of its rows collide on {}", uniq(arg)),
        "secondTime" => format!("ON CONFLICT DO UPDATE would update a row the same statement inserted, on {}", uniq(arg)),
        "generated" => format!("it gives GENERATED ALWAYS column {} a value", col(arg)),
        "noArbiter" => "no unique constraint can arbitrate its conflict target: none matches it, or one that does is deferrable".into(),
        "nothingInserted" => "it inserts no row".into(),
        other => format!("the canonical run ends in `{other}`"),
    };
    // The witness reads a partial unique index as total, so a collision on one is not always one
    // in Postgres, which checks the index only for the rows its predicate holds of.
    let on_partial = matches!(tag, "unique" | "secondTime") && uniq(arg).starts_with(translate::PARTIAL_INDEX);
    if on_partial {
        return format!(
            "the witness finds no run of the VALUES side with non-NULL parameters that succeeds: {why}, \
             which it reads as total"
        );
    }
    // The witness gives every computed cell of a column one value, which two cells that compute
    // from different parameters need not have. A collision on a key with such a column is then
    // the witness's, and not always Postgres's.
    let on_computed = matches!(tag, "unique" | "secondTime")
        && match (&p.witness, &p.computed, arg) {
            (translate::Witness::Spec(spec), Some(c), Some(u)) => spec.uniques.get(u).is_some_and(|(cols, _)| {
                cols.iter().any(|&i| p.col_names.get(i).is_some_and(|n| c.columns.contains(n)))
            }),
            _ => false,
        };
    if on_computed {
        return format!(
            "the witness finds no run of the VALUES side with non-NULL parameters that succeeds: {why}, \
             where it takes the computed cells of a column to be one value"
        );
    }
    // Where the statement's only arbiter is a partial index, the witness has none, and a collision
    // on any other key fails it. Postgres asks the arbiter first and skips a row it holds of, so
    // that key may never be looked at: `ON CONFLICT (a) WHERE deleted_at IS NULL DO NOTHING` over
    // two rows that are one completes, with the second skipped, where the witness sees the
    // primary key collide. A NULL in a `NOT NULL` column or a value for a `GENERATED ALWAYS` one
    // is raised before any index is asked, so those stay the statement's.
    if tag == "unique" {
        if let Some(arbiter) = p.unmodelled_arbiter.and_then(|u| p.unique_names.get(u)) {
            return format!(
                "the witness finds no run of the VALUES side with non-NULL parameters that succeeds: {why}, \
                 and it does not model the statement's arbiter, the {arbiter}, which may skip the row first"
            );
        }
    }
    format!("the VALUES side fails every run with non-NULL parameters: {why}")
}

/// Check every case; returns one JSON record per case, in input order.
pub fn check(
    cases: &[Case],
    lean: &run::Lean,
    batch: usize,
    jobs: usize,
    keep: Option<&Path>,
    with_plan: bool,
) -> Result<Vec<(String, Value)>, String> {
    let translated: Vec<Result<LeanPair, Refusal>> = cases
        .iter()
        .map(|c| match &c.pair {
            Err(r) => Err(r.clone()),
            Ok((a, b)) => translate(a, b, &c.schema),
        })
        .collect();
    let pair = |i: usize| translated[i].as_ref().unwrap();
    // A large pair gets a batch of its own, so that if it is slow it cannot time out others.
    let rows = |i: usize| match &pair(i).a.src {
        translate::LSource::Values(r) => r.len(),
        translate::LSource::Unnest(_) => 0,
    };
    let (large, small): (Vec<usize>, Vec<usize>) =
        (0..cases.len()).filter(|&i| translated[i].is_ok()).partition(|&i| rows(i) > LARGE_ROWS);
    let todo: Vec<usize> = small.iter().chain(&large).copied().collect();
    let mut batches: Vec<&[usize]> = small.chunks(batch.max(1)).collect();
    batches.extend(large.chunks(1));

    let dir = match keep {
        Some(d) => d.to_path_buf(),
        // One directory per call, not per process: two calls in one process (two tests, say) would
        // otherwise overwrite each other's batch files, and the audit would read the other's.
        None => {
            static CALLS: AtomicUsize = AtomicUsize::new(0);
            let n = CALLS.fetch_add(1, Ordering::SeqCst);
            std::env::temp_dir().join(format!("sqleq-lean-{}-{n}", std::process::id()))
        }
    };
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if !todo.is_empty() {
        lean.build()?;
    }

    // Pass 1: every proof and every witness.
    let mut files = Vec::new();
    let mut layouts = Vec::new();
    for (bi, members) in batches.iter().enumerate() {
        let pairs: Vec<&LeanPair> = members.iter().map(|&i| pair(i)).collect();
        let (src, entries) = emit::batch(&pairs);
        let file = dir.join(format!("batch{bi:05}.lean"));
        std::fs::write(&file, src).map_err(|e| format!("{}: {e}", file.display()))?;
        files.push(file);
        layouts.push(entries);
    }
    let start = Instant::now();
    let outputs = run_files(lean, &files, jobs)?;
    // Approximate Lean CPU time per pair: wall time times workers, spread over the pairs.
    let ms = start.elapsed().as_millis() as u64 * jobs.max(1) as u64 / todo.len().max(1) as u64;
    // (proof outcome, witness outcome, the claim the audit read) per case; `None` when the batch
    // timed out.
    type Got = (run::Outcome, Option<run::Outcome>, Option<run::Claim>);
    let mut got: Vec<Option<Got>> = vec![None; cases.len()];
    for (((members, entries), out), file) in batches.iter().zip(&layouts).zip(&outputs).zip(&files) {
        let Some(text) = out else { continue };
        // The audit reads the file Lean read, not the string that was written to it.
        let proofs: Vec<_> = entries.iter().map(|e| e.proof.clone()).collect();
        let src = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let po = run::outcomes(&src, text, &proofs);
        let claims = run::audit(&src).unwrap_or_default();
        for (k, ((&i, e), p)) in members.iter().zip(entries).zip(po).enumerate() {
            let w = e.witness.as_ref().map(|w| run::outcomes(&src, text, std::slice::from_ref(w)).remove(0));
            got[i] = Some((p, w, claims.get(k).copied()));
        }
    }

    // Pass 2: why each failed witness failed.
    let failed: Vec<usize> = (0..cases.len())
        .filter(|&i| matches!(&got[i], Some((run::Outcome::Proved, Some(run::Outcome::Failed(_)), _))))
        .collect();
    let mut why: std::collections::HashMap<usize, String> = std::collections::HashMap::new();
    let chunks: Vec<&[usize]> = failed.chunks(batch.max(1)).collect();
    let mut rfiles = Vec::new();
    for (bi, members) in chunks.iter().enumerate() {
        let tagged: Vec<(usize, &LeanPair)> = members.iter().map(|&i| (i, pair(i))).collect();
        let file = dir.join(format!("reasons{bi:05}.lean"));
        std::fs::write(&file, emit::reasons(&tagged)).map_err(|e| format!("{}: {e}", file.display()))?;
        rfiles.push(file);
    }
    for out in run_files(lean, &rfiles, jobs)?.into_iter().flatten() {
        why.extend(run::reduced(&out));
    }
    // A reason can go missing when a batch file fails as a whole (seen once, under load, and not
    // reproducible alone). Retry those pairs one per file. The verdict does not depend on this:
    // the kernel already refused the witness. Only its explanation does.
    let missing: Vec<usize> = failed.iter().copied().filter(|i| !why.contains_key(i)).collect();
    let mut retry = Vec::new();
    for &i in &missing {
        let file = dir.join(format!("reason-retry{i}.lean"));
        std::fs::write(&file, emit::reasons(&[(i, pair(i))])).map_err(|e| format!("{}: {e}", file.display()))?;
        retry.push(file);
    }
    for out in run_files(lean, &retry, jobs)?.into_iter().flatten() {
        why.extend(run::reduced(&out));
    }

    if keep.is_none() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    Ok(cases
        .iter()
        .zip(&translated)
        .enumerate()
        .map(|(i, (c, t))| {
            let rec = match (t, &got[i]) {
                (Err(refusal), _) => {
                    json!({"verdict": refusal.verdict(), "reason": refusal.reason(), "ms": 0})
                }
                (Ok(p), g) => {
                    let (verdict, reason) = match g {
                        None => ("timeout".to_string(), None),
                        Some((run::Outcome::Failed(m), _, _)) => ("error".to_string(), Some(m.clone())),
                        Some((run::Outcome::Proved, w, claim)) => {
                            // The words follow the statement the audit read and the kernel proved.
                            let (proved, no_witness) = match claim {
                                Some(run::Claim::GatherGenerated) => (PROVED_GENERATED, NO_WITNESS_GENERATED),
                                Some(run::Claim::GatherComputed) => (PROVED_COMPUTED, NO_WITNESS_COMPUTED),
                                _ => (PROVED, NO_WITNESS),
                            };
                            match (&p.witness, w) {
                                (translate::Witness::Skip(r), _) => (no_witness.to_string(), Some(r.clone())),
                                (_, Some(run::Outcome::Proved)) => (proved.to_string(), None),
                                (_, _) => (
                                    no_witness.to_string(),
                                    Some(match why.get(&i) {
                                        Some(w) if !w.starts_with("ok") => explain(p, w),
                                        Some(w) => format!("witness: the kernel refused a run the model evaluates to `{w}`"),
                                        None => "the VALUES side's canonical run fails".to_string(),
                                    }),
                                ),
                            }
                        }
                    };
                    let mut v = json!({
                        "verdict": verdict, "shape": p.shape.name(), "flipped": p.flipped, "ms": ms
                    });
                    if let Some(r) = reason {
                        v["reason"] = json!(r);
                    }
                    if let Some(g) = &p.generated {
                        v["generated"] = generated_json(g);
                    }
                    if let Some(c) = &p.computed {
                        v["computed"] = computed_json(c);
                    }
                    if !p.unmodelled.is_empty() {
                        v["unmodelled"] = json!(p.unmodelled);
                    }
                    let checked = [
                        PROVED,
                        NO_WITNESS,
                        PROVED_GENERATED,
                        NO_WITNESS_GENERATED,
                        PROVED_COMPUTED,
                        NO_WITNESS_COMPUTED,
                    ];
                    if with_plan && checked.contains(&verdict.as_str()) {
                        v["replay"] = replay_plan(c, p);
                    }
                    v
                }
            };
            (c.name.clone(), rec)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `INSERT INTO w (id, a) … <tail>` as a `VALUES` and an `unnest` statement, over a table with
    /// a primary key on `id` (unique 0) and a partial unique index on `a` (unique 1).
    fn pair(tail: &str) -> LeanPair {
        let ddl = "CREATE TABLE w (id int PRIMARY KEY, a int NOT NULL, deleted_at timestamp); \
                   CREATE UNIQUE INDEX w_a_live ON w (a) WHERE deleted_at IS NULL;";
        let p = |s: &str| crate::parse::sql(&crate::internals::DIALECT, s).unwrap().remove(0);
        let a = format!("INSERT INTO w (id, a) VALUES ($1, $2), ($1, $2){tail}");
        let b = format!("INSERT INTO w (id, a) SELECT * FROM unnest($1::int[], $2::int[]){tail}");
        translate(&p(&a), &p(&b), &Schema::from_ddl(ddl)).unwrap()
    }

    #[test]
    fn a_collision_under_an_arbiter_the_witness_went_without_is_the_witnesss() {
        // #300's review. Under `DO NOTHING` with only a partial arbiter the witness has no arbiter,
        // so the two equal rows collide on the primary key. Postgres skips the second on the
        // arbiter before it looks at that key, and the statement completes: the failure is the
        // witness's, whichever constraint it meets first.
        let nothing = pair(" ON CONFLICT (a) WHERE deleted_at IS NULL DO NOTHING");
        let on_key = explain(&nothing, "unique 0");
        assert!(
            on_key.starts_with("the witness finds no run")
                && on_key.contains("collide on w_pkey (id)")
                && on_key.contains("does not model the statement's arbiter, the partial unique index on (a)"),
            "{on_key}"
        );
        let on_index = explain(&nothing, "unique 1");
        assert!(on_index.starts_with("the witness finds no run") && on_index.ends_with("which it reads as total"), "{on_index}");
        // What Postgres raises before it asks any index stays the statement's.
        assert!(explain(&nothing, "notNull 1").starts_with("the VALUES side fails every run"));

        // With the partial index as the witness's own arbiter, or with no conflict clause, a
        // collision on another key fails the statement in Postgres too.
        for tail in [" ON CONFLICT (a) WHERE deleted_at IS NULL DO UPDATE SET id = EXCLUDED.id", ""] {
            let p = pair(tail);
            let on_key = explain(&p, "unique 0");
            assert_eq!(on_key, "the VALUES side fails every run with non-NULL parameters: two of its rows collide on w_pkey (id)", "{tail}");
            assert!(explain(&p, "unique 1").ends_with("which it reads as total"), "{tail}");
        }
    }

    /// The witness takes the computed cells of a column to be one value. Two that compute from
    /// different parameters need not be, so a collision on a key they are in is the witness's.
    #[test]
    fn a_collision_on_a_computed_column_is_the_witnesss() {
        let ddl = "CREATE TABLE k (id int PRIMARY KEY, slug text UNIQUE, n int);";
        let p = |s: &str| crate::parse::sql(&crate::internals::DIALECT, s).unwrap().remove(0);
        let a = "INSERT INTO k (id, slug, n) VALUES ($1, lower($2), 1), ($3, lower($4), 1)";
        let b = "INSERT INTO k (id, slug, n) SELECT * FROM unnest($1::int[], $2::text[], $3::int[])";
        let pair = translate(&p(a), &p(b), &Schema::from_ddl(ddl)).unwrap();
        let on_slug = explain(&pair, "unique 1");
        assert!(
            on_slug.starts_with("the witness finds no run")
                && on_slug.contains("collide on k_slug_key (slug)")
                && on_slug.ends_with("where it takes the computed cells of a column to be one value"),
            "{on_slug}"
        );
        // A key with no computed column, and what Postgres raises before any key, stay the statement's.
        assert!(explain(&pair, "unique 0").starts_with("the VALUES side fails every run"));
        assert!(explain(&pair, "notNull 0").starts_with("the VALUES side fails every run"));
    }
}
