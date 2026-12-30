// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! One case through the frontend and, when asked, the QED prover. The SQLSolver axis
//! (sqleq-solver, the default prover) answers in a pass of its own (`axes::solver`), into the
//! `s_*` fields.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;

use crate::ByDialect;
use crate::check::inputs::{
    first_row_name, header_dialect, suffix, triviality_from_ir, triviality_from_text, CorpusRow, Item, Written,
};
use crate::check::proc::run_cmd;
use crate::check::util::{tail, truthy};

// Status taxonomy: the frontend's and, when asked, the QED prover's.
/// The QED prover proved the two queries equivalent.
pub const PROVABLE: &str = "provable";
/// The QED prover proved the two queries return the same rows, and a query ends in an `ORDER BY`
/// the frontend does not show the same on both sides ([`Case::order`]): a proof of the rows, which
/// says nothing of their order (#474).
pub const PROVABLE_UNORDERED: &str = "provable-unordered";
/// The QED prover ran but could not prove equivalence.
pub const UNPROVABLE: &str = "unprovable";
/// The frontend would not lower the SQL (see `refuse_kind`).
pub const REFUSED: &str = "refused";
/// The QED prover panicked / crashed on the case.
pub const PANIC: &str = "panic";
/// Exceeded the per-case wall-clock budget.
pub const TIMEOUT: &str = "timeout";
/// Anything else (e.g. JSON it couldn't read).
pub const ERROR: &str = "error";
/// Lowered, and the qed axis was not asked (see `--axes`).
pub const LOWERED: &str = "lowered";

pub const STATUS_ORDER: [&str; 8] =
    [PROVABLE, PROVABLE_UNORDERED, UNPROVABLE, TIMEOUT, REFUSED, PANIC, ERROR, LOWERED];

/// What a word that claims the two queries equivalent ends in, on a case whose order the frontend
/// does not show the same ([`Case::unordered`]): `proved-unordered`, `reflexive-unordered`. Such a
/// word still claims the same rows, and no longer the same order.
pub const UNORDERED: &str = "-unordered";
/// What a word that claims the pair equivalent ends in, of a case whose plan is lowered under the
/// gather rule ([`Case::gathered`]): the claim is of the pair that rule binds, in which the
/// `unnest` side's arrays are the `VALUES` side's rows, and not of the pair with `$N` bound alike.
/// No such word is evidence for a pair ([`crate::check::suite::evidence_equivalent`]): the
/// provers cross-check the family, and decide nothing of it.
pub const GATHER: &str = "-gather";
/// The frontend's option that has it lower a pair of the gather rule's shape under the rule
/// ([`crate::gathering`]).
const GATHER_FLAG: &str = "--gather";

pub fn status_rank(status: &str) -> usize {
    STATUS_ORDER.iter().position(|s| *s == status).unwrap_or(99)
}

/// One cvc5 axis's fields of a case, borrowed together.
pub struct Cvc5Slot<'a> {
    pub bucket: &'a mut Option<String>,
    pub verdict: &'a mut Option<String>,
    pub ms: &'a mut Option<Value>,
    pub note: &'a mut String,
    pub raw: &'a mut Option<Value>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Case {
    /// Display name (path relative to a common root).
    pub name: String,
    /// The source path, as it was collected.
    pub path: String,
    pub status: String,
    /// Harness-measured total wall time (s).
    pub wall: f64,
    pub lower_wall: f64,
    pub prove_wall: f64,
    /// parse | unsupported | schema | parameter-misaligned
    pub refuse_kind: String,
    /// The frontend produced a plan (or the input was one).
    pub lowered: bool,
    pub complete_fragment: bool,
    pub smt_timed_out: bool,
    pub nontrivial_perms: bool,
    /// The two queries are the same; `None` = undetermined.
    pub trivial: Option<bool>,
    /// "ir" | "text" -- how `trivial` was decided.
    pub trivial_basis: String,
    /// The full prover Stats from `.result`.
    pub stats: Value,
    /// Error detail when not provable/unprovable.
    pub message: String,
    /// Why QED was not handed the plan although there is one: a node its IR has no reading of
    /// (`intersectAll`, `exceptAll`), on which it would fail to deserialize the plan. Its answer is
    /// then `no-plan`, as for a pair that never lowered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub qed_unasked: Option<String>,
    // The SQLSolver axis, only when it was asked. `s_verdict` is that prover's raw label, kept
    // beside the bucket purely for audit: nothing may branch on it, because `NEQ` is not a
    // refutation.
    pub s_bucket: Option<String>,
    pub s_verdict: Option<String>,
    pub s_ms: Option<Value>,
    pub s_note: String,
    // The cvc5 axis, only when it is asked: its bucket, cvc5's raw verdict kept for audit, its wall
    // time and a note -- the model's tables on `model`, the reason on anything else.
    pub c_bucket: Option<String>,
    pub c_verdict: Option<String>,
    pub c_ms: Option<Value>,
    pub c_note: String,
    // The cvc5-bounded axis, only when it is asked: the same, for sqleq-cvc5 under `--bound`, which
    // looks for a small database on which the two encodings differ instead of a proof.
    pub b_bucket: Option<String>,
    pub b_verdict: Option<String>,
    pub b_ms: Option<Value>,
    pub b_note: String,
    /// Under `--expect pinned`, the bound the pair's `cvc5-bound:` line names, at which the
    /// cvc5-bounded axis is asked about it in place of `--cvc5-bound` ([`crate::check::suite::CVC5_BOUND`]).
    #[serde(skip)]
    pub cvc5_bound: Option<u32>,
    // The Lean axis, only when it is asked: sqleq-lean's own verdict on the pair file (it reads the
    // .sql itself, so it answers whatever the frontend did).
    pub l_verdict: Option<String>,
    pub l_reason: String,
    pub l_shape: String,
    pub l_ms: Option<Value>,
    // The sqleq-fuzz axis, only when `fuzz` is among --axes: its label's kind (the part before the
    // first `:`), the counterexample or the reason, and its wall time.
    pub f_verdict: Option<String>,
    pub f_note: String,
    pub f_ms: Option<u64>,
    /// The combined verdict, only under `--portfolio`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub portfolio: Option<crate::check::portfolio::Outcome>,
    /// A refused case whose two sides normalize to the same query: settled by reflexivity without
    /// being lowered. The frontend says so in its corpus report's `reflexive` status, and for a
    /// single pair in a [`crate::REFLEXIVE_NOTE`] line ahead of the refusal.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub reflexive: bool,
    /// Each backend's own record, unbucketed: the fuzz label with its partial-trial count, the
    /// solver's row, the Lean record. Kept for a consumer that needs more than the bucket.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub f_raw: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub s_raw: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub c_raw: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub b_raw: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub l_raw: Option<Value>,
    /// The end of the prover's stdout and stderr when it crashed: the signature a crash is told
    /// apart by.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub q_tail: String,
    /// The prover's exit code when it crashed or panicked, minus the signal when a signal ended it:
    /// `-11` is the z3 null dereference, which only the code tells apart from other crashes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub q_rc: Option<i32>,
    /// The corpus row this case is, when it is one.
    #[serde(skip)]
    pub row: Option<CorpusRow>,
    /// The SQL the pair is written in, when it is not PostgreSQL: every answer on the case is about
    /// the pair as this dialect reads it. A pair file's is its header's or `--dialect`'s
    /// ([`crate::check::inputs::dialect_of`]); a `.json` plan's is the one the plan names.
    #[serde(skip_serializing_if = "is_postgres", serialize_with = "dialect_name")]
    pub dialect: crate::Dialect,
    /// What the frontend finds about the order of the two queries' rows, where one of them ends in
    /// an `ORDER BY` ([`crate::Order`]): the plan's `order` field, the frontend's note beside
    /// [`crate::REFLEXIVE_NOTE`] of a refused pair, or its corpus report's field. `None` where
    /// neither query has a final ordering, where the frontend said nothing of the pair, and under
    /// `--order ignore`, which does not read it.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "order_json")]
    pub order: Option<crate::Order>,
    /// How the plan relates the parameters of the pair's two statements, where it is not by `$N`
    /// alike: the plan's `binding` field ([`crate::ir::binding`]). The frontend writes a plan
    /// under the gather rule only where it is asked to, as [`lower`] asks.
    #[serde(skip_serializing_if = "is_index", serialize_with = "binding_name")]
    pub binding: crate::ir::Binding,
}

fn is_index(b: &crate::ir::Binding) -> bool {
    *b == crate::ir::Binding::Index
}

fn binding_name<S: serde::Serializer>(b: &crate::ir::Binding, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(b.name().unwrap_or("index"))
}

fn is_postgres(d: &crate::Dialect) -> bool {
    d.pick(ByDialect { postgres: true, mysql: false, sqlite: false })
}

fn dialect_name<S: serde::Serializer>(d: &crate::Dialect, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(d.name())
}

/// The finding as the plan spells it: `{"finding": .., "reason": ..}`.
fn order_json<S: serde::Serializer>(o: &Option<crate::Order>, s: S) -> Result<S::Ok, S::Error> {
    use serde::Serialize as _;
    o.map(crate::Order::to_json).serialize(s)
}

/// What the plan at `path` says of the pair as a whole, read without the plan: the dialect it
/// names ([`crate::ir::dialect`]), what the frontend found about the order of the two queries'
/// rows ([`crate::Order::of_plan`]), and the binding it was lowered under
/// ([`crate::ir::binding`]). Only the three keys are looked at, and the rest is skipped
/// without recursing into it, however deep it nests. A file that is not a JSON object is
/// PostgreSQL's here, with no finding and `$N` bound alike, and its prover's to complain about.
fn plan_head(path: &Path) -> Result<(crate::Dialect, Option<crate::Order>, crate::ir::Binding), String> {
    #[derive(serde::Deserialize)]
    struct Head {
        dialect: Option<Value>,
        order: Option<Value>,
        // A field that is there is a name to read, `null` included: only a plan without the
        // field is one with `$N` bound alike.
        #[serde(default, deserialize_with = "present")]
        binding: Option<Value>,
    }
    fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
        <Value as serde::Deserialize>::deserialize(d).map(Some)
    }
    let head = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str::<Head>(&t).ok());
    let (dialect, order, binding) = head.map_or((None, None, None), |h| (h.dialect, h.order, h.binding));
    let order = order.and_then(|o| crate::Order::of_plan(&serde_json::json!({ "order": o })));
    // A binding this build has no name for: what a proof of the plan would say of the pair is not
    // known, so the case has no plan to ask a prover about.
    let binding = match binding {
        None => crate::ir::Binding::Index,
        Some(name) => crate::ir::binding(&serde_json::json!({ "binding": name }))
            .map_err(|e| format!("the plan is lowered under a binding this build does not read ({e})"))?,
    };
    match dialect {
        None => Ok((crate::Dialect::Postgres, order, binding)),
        Some(name) => crate::ir::dialect(&serde_json::json!({ "dialect": name }))
            .map(|d| (d, order, binding))
            .map_err(|e| format!("the plan is lowered under a dialect this build does not read ({e})")),
    }
}

impl Case {
    /// Whether a query of the pair ends in an `ORDER BY` the frontend does not show the same on
    /// both sides ([`Case::order`]): every word that claims the pair equivalent then ends in
    /// [`UNORDERED`], and claims the rows only.
    pub fn unordered(&self) -> bool {
        matches!(self.order, Some(crate::Order::Unordered(_)))
    }

    /// Whether the plan carries the values the two queries sort by as columns after their own
    /// ([`crate::Order::Keys`]). A proof of it is a proof of the pair, rows and order. An
    /// instance on which its two queries differ (a cvc5 `model`) is not one on which the pair's
    /// do: the two may differ there in a key alone, and two queries can return one list sorted
    /// by two values (by a `numeric` column `n` and by `n + 1`). It refutes the plan, as every
    /// model does, and so contradicts a proof of that plan.
    pub fn keyed(&self) -> bool {
        matches!(self.order, Some(crate::Order::Keys))
    }

    /// Whether the plan is lowered under the gather rule ([`Case::binding`]): every word that
    /// claims the pair equivalent then ends in [`GATHER`], and claims the pair the rule binds.
    pub fn gathered(&self) -> bool {
        self.binding == crate::ir::Binding::Gather
    }

    /// `word`, a word that claims the two queries equivalent, as this case's axis says it:
    /// with [`GATHER`] on the end where the case is [`Case::gathered`], and otherwise with
    /// [`UNORDERED`] where it is [`Case::unordered`]. The gather rule is stated of two `INSERT`s,
    /// which return no list to order.
    pub fn claim(&self, word: &str) -> String {
        if self.gathered() {
            format!("{word}{GATHER}")
        } else if self.unordered() {
            format!("{word}{UNORDERED}")
        } else {
            word.to_string()
        }
    }

    /// Whether `prover` (`qed` or `sqleq-solver`) proved the case: `provable`, or sqleq-solver's
    /// `proved` / `proved-literal`. Both count a pair whose two plans are one, as each prover reads it.
    /// A proof of the rows alone (`provable-unordered`, `proved-unordered`) is not one: the two
    /// queries are not shown to return one list. Neither is a proof of a plan lowered under the
    /// gather rule (`proved-gather`), which is of another pair than the one with `$N` bound alike.
    pub fn proved_by(&self, prover: &str) -> bool {
        match prover {
            "qed" => self.status == PROVABLE,
            "sqleq-solver" => {
                matches!(self.s_bucket.as_deref(), Some(crate::check::axes::solver::PROVED | crate::check::axes::solver::PROVED_LITERAL))
            }
            _ => false,
        }
    }

    pub fn new(name: &str, path: &str) -> Case {
        Case {
            name: name.to_string(),
            path: path.to_string(),
            status: ERROR.to_string(),
            wall: 0.0,
            lower_wall: 0.0,
            prove_wall: 0.0,
            refuse_kind: String::new(),
            lowered: false,
            complete_fragment: false,
            smt_timed_out: false,
            nontrivial_perms: false,
            trivial: None,
            trivial_basis: String::new(),
            stats: Value::Object(Default::default()),
            message: String::new(),
            s_bucket: None,
            s_verdict: None,
            s_ms: None,
            s_note: String::new(),
            c_bucket: None,
            c_verdict: None,
            c_ms: None,
            c_note: String::new(),
            b_bucket: None,
            b_verdict: None,
            b_ms: None,
            b_note: String::new(),
            cvc5_bound: None,
            l_verdict: None,
            l_reason: String::new(),
            l_shape: String::new(),
            l_ms: None,
            f_verdict: None,
            f_note: String::new(),
            f_ms: None,
            portfolio: None,
            reflexive: false,
            f_raw: None,
            s_raw: None,
            c_raw: None,
            b_raw: None,
            l_raw: None,
            q_tail: String::new(),
            q_rc: None,
            qed_unasked: None,
            row: None,
            dialect: crate::Dialect::Postgres,
            order: None,
            binding: crate::ir::Binding::Index,
        }
    }

    /// The fields of one of the two cvc5 axes: `cvc5`'s, or `cvc5-bounded`'s when `bounded`.
    pub fn cvc5_slot(&mut self, bounded: bool) -> Cvc5Slot<'_> {
        if bounded {
            Cvc5Slot { bucket: &mut self.b_bucket, verdict: &mut self.b_verdict, ms: &mut self.b_ms, note: &mut self.b_note, raw: &mut self.b_raw }
        } else {
            Cvc5Slot { bucket: &mut self.c_bucket, verdict: &mut self.c_verdict, ms: &mut self.c_ms, note: &mut self.c_note, raw: &mut self.c_raw }
        }
    }

    /// The bucket of one of the two cvc5 axes, as [`Case::cvc5_slot`] picks it.
    pub fn cvc5_bucket(&self, bounded: bool) -> Option<&str> {
        if bounded { self.b_bucket.as_deref() } else { self.c_bucket.as_deref() }
    }

    pub fn of(item: &Item) -> Case {
        let mut c = Case::new(&item.name, &item.path.to_string_lossy());
        c.row = item.row.clone();
        c.dialect = item.dialect;
        c
    }

    pub fn is_sql(&self) -> bool {
        self.path.ends_with(".sql")
    }

    /// Whether there is a pair for the axes that read it themselves -- fuzz and Lean: a `.sql`
    /// file, or a corpus row. A pre-lowered `.json` plan has none.
    pub fn has_pair(&self) -> bool {
        self.row.is_some() || self.is_sql()
    }
}

/// Map the frontend's stderr to (refuse_kind, one-line reason).
///
/// The four kinds mirror `FrontendError`: a `PARSE ERROR:` prefix means Postgres's grammar rejected
/// the text, `unsupported:` means Postgres accepts the input and we declined to lower it,
/// `parameter-misaligned:` means the two queries' `$N` do not line up, and anything else is input
/// Postgres rejects or that is not a pair (unresolved column, wrong number of queries, bad DDL) --
/// which `Display` leaves unprefixed because those messages are already self-describing.
pub fn classify_refusal(err: &str) -> (String, String) {
    let reason = tail(err);
    let reason = if reason.is_empty() { "frontend produced no JSON output".to_string() } else { reason };
    let kind = if reason.starts_with("PARSE ERROR") {
        "parse"
    } else if reason.starts_with("unsupported:") {
        "unsupported"
    } else if reason.starts_with("parameter-misaligned:") {
        "parameter-misaligned"
    } else {
        "schema"
    };
    (kind.to_string(), reason)
}

/// Whether the frontend declined, as opposed to failed: it exits 1 with its reason on stderr for
/// every refusal (`main` returns `ExitCode::FAILURE`). A panic exits 101, a stack overflow aborts,
/// a signal leaves no exit code at all, and none of them is a reason to read as a refusal's kind --
/// a `SIGSEGV` with nothing on stderr would otherwise be filed as a `schema` refusal, and pinned as
/// one.
pub fn declined(r: &crate::check::proc::Run) -> bool {
    r.rc == 1 && !tail(&r.err).is_empty()
}

/// What a backend that failed without answering left behind: its exit code, or the signal that
/// ended it, and the last line it printed (`quiet` when it printed nothing). A Rust panic's last
/// line is the hint about `RUST_BACKTRACE`, so the line read is the one above it: the panic's
/// message.
pub fn failed(who: &str, r: &crate::check::proc::Run, quiet: &str) -> String {
    let how = if r.rc < 0 { format!("killed by signal {}", -r.rc) } else { format!("exit {}", r.rc) };
    let why = r
        .err
        .lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty() && !l.starts_with("note: run with `RUST_BACKTRACE"))
        .unwrap_or("");
    if why.is_empty() {
        format!("{who} {how} {quiet}")
    } else {
        format!("{who} {how}: {why}")
    }
}

/// The frontend flags a `.sql` case's `-- catalog:` header asks for (none when absent).
///
/// A pair whose queries use `$N` needs an inferred catalog: under the default, declared one the
/// frontend refuses a bare placeholder. An unknown value is an error, rather than silently lowering
/// against a catalog the case did not ask for.
///
/// `default` is `--catalog`'s choice, for a case whose header names none: a header always wins,
/// because it states what that one pair needs.
///
/// The header is read by the reader `sqleq-frontend` reads it with
/// ([`crate::check::inputs::header_catalog`]), so the flags named here never disagree with what
/// the frontend makes of the file, which it refuses a flag against.
pub fn catalog_flags(src: &Path, default: Option<&str>) -> Result<Vec<String>, String> {
    let named = |c: &str| {
        crate::check::suite::catalog_flags(c)
            .map(|f| f.iter().map(|s| s.to_string()).collect())
            .ok_or_else(|| format!("unknown `catalog: {c}`"))
    };
    if suffix(src) != ".sql" {
        return named(default.unwrap_or("declared"));
    }
    let text = std::fs::read_to_string(src).map_err(|e| format!("{}: {e}", src.display()))?;
    match crate::check::inputs::header_catalog(&text, src)? {
        Some(name) => named(name),
        None => named(default.unwrap_or("declared")),
    }
}

/// Record whether this case is `x` against `x`. Prefers the IR test and falls back to the source
/// text when there is no IR -- a refusal still has a triviality, and it is worth knowing whether
/// the refusals are landing on the pairs that would have counted.
pub fn set_triviality(case: &mut Case, plan_path: Option<&Path>, src: &Path) {
    if let Some(p) = plan_path {
        let verdict = std::fs::read_to_string(p)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| triviality_from_ir(&v));
        if let Some(v) = verdict {
            case.trivial = Some(v);
            case.trivial_basis = "ir".into();
            return;
        }
    }
    if suffix(src) != ".json" {
        if let Some(v) = std::fs::read_to_string(src).ok().and_then(|t| triviality_from_text(&t)) {
            case.trivial = Some(v);
            case.trivial_basis = "text".into();
        }
    }
}

/// A case's display name may be a relative path; a job file's name may not.
pub fn ss_slug(name: &str) -> String {
    let mut out = String::new();
    let mut in_run = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-') {
            out.push(ch);
            in_run = false;
        } else if !in_run {
            out.push('_');
            in_run = true;
        }
    }
    if out.is_empty() {
        "case".into()
    } else {
        out
    }
}

/// Where a case runs: its own directory, kept under `--keep` or removed afterwards.
pub struct Workdir {
    pub path: PathBuf,
    cleanup: bool,
}

/// The name of a case's directory under `--keep`.
pub fn keep_name(name: &str) -> String {
    name.replace('/', "__")
}

impl Workdir {
    /// A fresh directory for the case: a new temporary one, or under `--keep` the case's own one,
    /// emptied first. Every stage reads back a file it expects to have just written -- the plan,
    /// the prover's `.result`, the sqleq-solver row, the Lean record, the corpus report -- so a
    /// previous run's file left in place would be reported as this run's answer whenever this run
    /// wrote none: a backend that crashed, was killed, or answered nothing.
    pub fn new(keep_dir: Option<&Path>, name: &str) -> std::io::Result<Workdir> {
        match keep_dir {
            Some(k) => {
                let p = k.join(keep_name(name));
                match std::fs::symlink_metadata(&p) {
                    Ok(m) if m.is_dir() => std::fs::remove_dir_all(&p)?,
                    Ok(_) => {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::AlreadyExists,
                            format!("{} exists and is not a directory", p.display()),
                        ))
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e),
                }
                std::fs::create_dir_all(&p)?;
                Ok(Workdir { path: p, cleanup: false })
            }
            None => Ok(Workdir { path: crate::check::util::make_temp_dir("sqleq-")?, cleanup: true }),
        }
    }
}

impl Drop for Workdir {
    fn drop(&mut self) {
        if self.cleanup {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

/// What a case's prover stage needs besides the case itself.
#[derive(Clone, Debug, Default)]
pub struct Stage {
    pub frontend: String,
    pub prover: Option<String>,
    pub timeout: f64,
    pub smt_timeout_ms: Option<u64>,
    pub keep_dir: Option<PathBuf>,
    pub ss_dir: Option<PathBuf>,
    /// The directory the cvc5 axes' jobs are kept in, when one is asked: one job a case, which
    /// both read.
    pub cvc5_dir: Option<PathBuf>,
    /// Which of the two cvc5 axes are asked: `cvc5`, and `cvc5-bounded`.
    pub cvc5_axes: [bool; 2],
    /// `--catalog`: the catalog a case is lowered against when its header names none.
    pub catalog: Option<String>,
    /// `--qed-mem-gib`, in bytes.
    pub qed_mem: Option<u64>,
    /// Whether the frontend's finding about the order of the two queries' rows is read onto the
    /// case ([`Case::order`]): not under `--order ignore`.
    pub ordered: bool,
}

fn s(v: &str) -> String {
    v.to_string()
}

/// The frontend, then the prover, on one case.
pub fn run_case(item: &Item, st: &Stage) -> Case {
    let mut case = Case::of(item);
    let (src, name) = (item.path.as_path(), item.name.as_str());
    let mut t0 = Instant::now();
    let wd = match Workdir::new(st.keep_dir.as_deref(), name) {
        Ok(w) => w,
        Err(e) => {
            case.message = format!("cannot create a work directory: {e}");
            return case;
        }
    };
    // The SQLSolver axis asks about every job in its directory, so a job this run of the case does
    // not package -- the retry pass re-runs a case, and its frontend may fail the second time -- must
    // not be left there from the first.
    let job = st.ss_dir.as_ref().map(|d| d.join(format!("{}.job.jsonl", ss_slug(name))));
    if let Some(job) = &job {
        let _ = std::fs::remove_file(job);
    }
    // Likewise the cvc5 axis's job, for the same reason.
    let cvc5_job = st.cvc5_dir.as_ref().map(|d| d.join(format!("{}.job.jsonl", ss_slug(name))));
    if let Some(job) = &cvc5_job {
        let _ = std::fs::remove_file(job);
    }
    let Some(json_name) = lower(&mut case, src, &wd.path, &st.frontend, st.catalog.as_deref(), st.timeout, st.ordered)
    else {
        case.wall = t0.elapsed().as_secs_f64();
        return case;
    };
    // The cvc5 axis's job: the plan itself under the case's name, no frontend needed. Written
    // before the prover runs, like the SQLSolver axis's, so a prover timeout costs it nothing.
    if let Some(job) = &cvc5_job {
        if let Err(e) = crate::check::axes::cvc5::write_job(name, &wd.path.join(&json_name), job) {
            for bounded in [false, true].into_iter().filter(|b| st.cvc5_axes[usize::from(*b)]) {
                let slot = case.cvc5_slot(bounded);
                *slot.bucket = Some(s(crate::check::axes::cvc5::ERROR));
                *slot.note = format!("could not write the cvc5 job: {e}");
            }
        }
    }

    // 1b) Package the plan for the SQLSolver axis, while the workdir still exists. Built before the
    // QED prover runs, so a QED timeout does not also cost the SQLSolver axis; its own cost is
    // discounted from `case.wall` so a second-opinion run's timings stay comparable to one without
    // it.
    if let Some(job) = &job {
        t0 += Duration::from_secs_f64(package(&mut case, &st.frontend, &wd.path, &json_name, job, st.timeout));
    }

    let Some(prover) = &st.prover else {
        case.status = s(LOWERED);
        case.wall = t0.elapsed().as_secs_f64();
        return case;
    };
    let remaining = (st.timeout - case.lower_wall).max(1.0);
    prove(&mut case, &wd.path, &json_name, prover, remaining, st.smt_timeout_ms, st.qed_mem);
    case.wall = t0.elapsed().as_secs_f64();
    case
}

/// The first stage: lower SQL -> JSON in `workdir`, or take a pre-parsed plan as it is. Returns the
/// plan's file name when there is one to prove, and `None` when the case is already decided
/// (refused, timed out, or an error), with its status set.
///
/// `ordered` says whether what the frontend found about the order of the two queries' rows is
/// read onto the case ([`Case::order`]); `--order ignore` leaves it unread, and every word on the
/// case is then what it was before #474.
pub fn lower(
    case: &mut Case,
    src: &Path,
    workdir: &Path,
    frontend: &str,
    catalog: Option<&str>,
    timeout: f64,
    ordered: bool,
) -> Option<String> {
    if let Some(row) = case.row.clone() {
        return lower_row(case, &row, workdir, frontend, catalog, timeout, ordered);
    }
    let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let json_name = format!("{stem}.json");
    let json_path = workdir.join(&json_name);

    if suffix(src) == ".json" {
        // Pre-parsed relational plan: skip the frontend stage entirely.
        if let Err(e) = std::fs::copy(src, &json_path) {
            case.message = format!("cannot copy {}: {e}", src.display());
            return None;
        }
    } else {
        let sql_name = format!("{stem}.sql");
        if let Err(e) = std::fs::copy(src, workdir.join(&sql_name)) {
            case.message = format!("cannot copy {}: {e}", src.display());
            return None;
        }
        let flags = match catalog_flags(src, catalog) {
            Ok(f) => f,
            Err(e) => {
                case.message = e;
                return None;
            }
        };
        let mut argv = vec![frontend.to_string()];
        argv.extend(flags);
        // Named only where it is not what the frontend reads the file as by itself: a PostgreSQL
        // case is lowered by the very command it always was. The frontend reads the header too,
        // so a file whose header names a dialect there is no reading of (here by
        // `--other-dialects-as`) is named its dialect whatever that is: the frontend refuses such
        // a file unless it is told what to read it as.
        let passed_over = std::fs::read_to_string(src)
            .is_ok_and(|text| matches!(header_dialect(&text, src), Ok(Some(Written::Other(_)))));
        if passed_over || case.dialect.pick(ByDialect { postgres: false, mysql: true, sqlite: true }) {
            argv.extend([s("--dialect"), s(case.dialect.name())]);
        }
        // Where no order is read, the plan is of the rows alone: no sort key is in it to prove.
        if !ordered {
            argv.extend([s("--order"), s("ignore")]);
        }
        // A pair of the gather rule's shape is lowered under the rule, where it binds: this
        // harness reads the plan's `binding` and words every claim on the case by it
        // ([`Case::gathered`]). The rule is stated of PostgreSQL.
        if case.dialect.pick(ByDialect { postgres: true, mysql: false, sqlite: false }) {
            argv.push(s(GATHER_FLAG));
        }
        argv.extend([sql_name, json_name.clone()]);
        let fr = run_cmd(&argv, workdir, timeout, &[]);
        case.lower_wall = fr.wall;
        if fr.timed_out {
            case.status = s(TIMEOUT);
            case.message = s("frontend timed out");
            set_triviality(case, None, src);
            return None;
        }
        // The frontend's exit code is meaningful, but check the artifact too: a zero exit with no
        // JSON is still a case we cannot prove, and silently proving nothing would be worse.
        let empty = std::fs::metadata(&json_path).map_or(true, |m| m.len() == 0);
        if fr.rc != 0 || empty {
            if declined(&fr) {
                case.status = s(REFUSED);
                (case.refuse_kind, case.message) = classify_refusal(&fr.err);
                case.reflexive = fr.err.lines().any(|l| l.trim() == crate::REFLEXIVE_NOTE);
                // Beside that note, what the two sides' final orderings are, where they are not
                // shown the same: the pair is settled as the same rows, and not as one list.
                if ordered && case.reflexive {
                    case.order = fr.err.lines().find_map(crate::Order::of_note);
                }
            } else {
                // Not a refusal, whatever stderr ends with: a crash says nothing about the pair, so
                // it must neither be pinned as one nor escape the retry pass.
                case.status = s(ERROR);
                case.message = failed("frontend", &fr, "without writing a plan");
            }
            set_triviality(case, None, src);
            return None;
        }
    }
    // The plan says which SQL it is a plan of. A plan handed in as one is read as it says; the plan
    // of a pair file has to say what the case does, or every prover's answer would be about another
    // pair than the one the fuzz runs.
    let (order, binding) = match plan_head(&json_path) {
        Ok((said, order, binding)) if suffix(src) == ".json" => {
            case.dialect = said;
            (order, binding)
        }
        Ok((said, order, binding)) if said == case.dialect => (order, binding),
        Ok((said, _, _)) => {
            case.message =
                format!("the frontend lowered the pair as {}, and the case is written in {}", said.name(), case.dialect.name());
            return None;
        }
        Err(e) => {
            case.message = e;
            return None;
        }
    };
    case.lowered = true;
    case.order = order.filter(|_| ordered);
    case.binding = binding;
    set_triviality(case, Some(&json_path), src);
    Some(json_name)
}

/// Lower a corpus row through the frontend's own corpus mode, handed the row as a one-row CSV, so it
/// is read, lowered and reported exactly as that row of the whole file would be -- its DDL through
/// the corpus mode's lenient reader, not the stricter one a `.sql` file's goes through. The report
/// says `emit`, `refuse` or `reflexive` (refused, but settled by reflexivity), with the refusal's
/// kind and reason.
fn lower_row(
    case: &mut Case,
    row: &CorpusRow,
    workdir: &Path,
    frontend: &str,
    catalog: Option<&str>,
    timeout: f64,
    ordered: bool,
) -> Option<String> {
    let flags = match crate::check::suite::catalog_flags(catalog.unwrap_or("declared")) {
        Some(f) => f.iter().map(|s| s.to_string()),
        None => {
            case.message = format!("unknown catalog `{}`", catalog.unwrap_or_default());
            return None;
        }
    };
    let csv = match row.write_csv(workdir, "row.csv") {
        Ok(p) => p,
        Err(e) => {
            case.message = format!("cannot write the row: {e}");
            return None;
        }
    };
    let mut argv = vec![frontend.to_string()];
    argv.extend(flags);
    if !ordered {
        argv.extend(["--order".to_string(), "ignore".to_string()]);
    }
    // As for a pair file ([`lower`]): a corpus row is read as PostgreSQL.
    argv.push(GATHER_FLAG.to_string());
    argv.extend([
        "--csv".to_string(),
        csv.to_string_lossy().into_owned(),
        "-o".into(),
        "lowered".into(),
        "--report".into(),
        "report.json".into(),
    ]);
    let fr = run_cmd(&argv, workdir, timeout, &[]);
    case.lower_wall = fr.wall;
    let text_trivial = |case: &mut Case| {
        let (a, b) = (&row.0.a, &row.0.b);
        if let Some(v) = triviality_from_text(&format!("{a};\n{b};")) {
            (case.trivial, case.trivial_basis) = (Some(v), "text".into());
        }
    };
    if fr.timed_out {
        case.status = s(TIMEOUT);
        case.message = s("frontend timed out");
        text_trivial(case);
        return None;
    }
    let report: Option<Value> =
        std::fs::read_to_string(workdir.join("report.json")).ok().and_then(|t| serde_json::from_str(&t).ok());
    let Some(detail) = report.as_ref().and_then(|r| r.pointer("/detail/0")) else {
        // No report is a frontend that died, not a refusal: there is no reason to give.
        case.message = {
            let why = tail(&fr.err);
            if why.is_empty() { format!("frontend exit {} with no report", fr.rc) } else { why }
        };
        text_trivial(case);
        return None;
    };
    let field = |k: &str| detail.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    match field("status").as_str() {
        "emit" => {
            let json_name = format!("{}.json", case.name);
            let json_path = workdir.join(&json_name);
            let lowered = workdir.join("lowered").join(format!("{}.json", first_row_name()));
            if let Err(e) = std::fs::rename(lowered, &json_path) {
                case.message = format!("the frontend reported a plan it did not write: {e}");
                return None;
            }
            // A plan whose head this build cannot read is no plan to ask a prover about: under
            // a binding it has no name for, a proof would be read as one of the pair.
            let (order, binding) = match plan_head(&json_path) {
                Ok((_, order, binding)) => (order, binding),
                Err(e) => {
                    case.message = e;
                    return None;
                }
            };
            case.lowered = true;
            case.order = order.filter(|_| ordered);
            case.binding = binding;
            set_triviality(case, Some(&json_path), Path::new(""));
            Some(json_name)
        }
        status => {
            case.status = s(REFUSED);
            case.refuse_kind = field("kind");
            case.message = field("reason");
            case.reflexive = status == "reflexive";
            // The report's `order` field of a reflexive row, spelled as a plan's.
            if ordered && case.reflexive {
                case.order = crate::Order::of_plan(detail);
            }
            text_trivial(case);
            None
        }
    }
}

/// Package the lowered plan as the SQLSolver axis's job at `job`: `{name, ir, schema}` built from
/// *this* JSON -- the same bytes the prover reads -- so nothing re-lowers the case and the two axes
/// cannot drift apart. A plan the bridge cannot express is `unsupported` on the case; a frontend
/// that could not read the plan back, write the job or run at all is an `error`, because the bridge
/// never got to say. Returns the wall time it took.
pub fn package(case: &mut Case, frontend: &str, workdir: &Path, json_name: &str, job: &Path, timeout: f64) -> f64 {
    // Only a job this call wrote is read as this case's.
    let _ = std::fs::remove_file(job);
    let argv = [
        frontend.to_string(),
        s("--sqlsolver"),
        s("--ir"),
        json_name.to_string(),
        s("--name"),
        case.name.clone(),
        s("-o"),
        job.to_string_lossy().into_owned(),
    ];
    let pack = run_cmd(&argv, workdir, timeout, &[]);
    if pack.rc != 0 || !job.exists() {
        // The bridge's refusal is the frontend's usual one, exit 1 with a reason; it shares that
        // code with the frontend's own I/O failures, which say `cannot read` or `cannot write`.
        let why = tail(&pack.err);
        let io = why.starts_with("cannot read ") || why.starts_with("cannot write ");
        if pack.timed_out {
            case.s_bucket = Some(s(crate::check::axes::solver::TIMEOUT));
            case.s_note = s("timed out packaging the plan");
        } else if declined(&pack) && !io {
            case.s_bucket = Some(s(crate::check::axes::solver::UNSUPPORTED));
            case.s_note = why;
        } else {
            case.s_bucket = Some(s(crate::check::axes::solver::ERROR));
            case.s_note = failed("could not package the plan: frontend", &pack, "without writing the job");
        }
    }
    pack.wall
}

/// The second stage: prove equivalence of the plan `json_name` in `workdir`, within `timeout`
/// seconds, and within `mem_bytes` of address space when that is set. The prover is asked about the
/// plan as QED may read it (`qed_plan`), and answers under the plan's own name.
pub fn prove(
    case: &mut Case,
    workdir: &Path,
    json_name: &str,
    prover: &str,
    timeout: f64,
    smt_timeout_ms: Option<u64>,
    mem_bytes: Option<u64>,
) {
    // A plan lowered under the gather rule is not handed to it: QED reads no `binding` and
    // echoes none, so its `provable` would be worded by this harness alone, and the family is
    // cross-checked by the provers that do.
    if case.gathered() {
        case.status = s(LOWERED);
        case.qed_unasked = Some(s("the plan is lowered under the gather rule, which QED is not asked under"));
        return;
    }
    // A plan with a node QED's IR has no reading of is not handed to it: it would panic on the
    // deserialization, and a panic says nothing about the pair. The bag set operations are nodes of
    // this frontend's own (docs/SOUNDNESS.md), which a set-semantics prover has no answer to.
    if let Some(node) = bag_set_op(&workdir.join(json_name)) {
        case.status = s(LOWERED);
        case.qed_unasked = Some(format!("the plan has an {node} node, which QED's IR cannot read"));
        return;
    }
    // Nor is a plan with `numeric` arithmetic handed over as it is written: QED is asked about a
    // copy in which that arithmetic is a function ([`qed_plan`]).
    let asked = match qed_plan(case.dialect, workdir, json_name) {
        Ok(asked) => asked,
        Err(why) => {
            case.status = s(LOWERED);
            case.qed_unasked = Some(why);
            return;
        }
    };
    let env: Vec<(String, String)> =
        smt_timeout_ms.map(|ms| vec![(s("QED_SMT_TIMEOUT"), ms.to_string())]).unwrap_or_default();
    let argv = [prover.to_string(), asked.clone()];
    let qr = crate::check::proc::run_limited(&argv, Some(workdir), &env, Some(timeout), mem_bytes);
    case.prove_wall = qr.wall;
    if qr.timed_out {
        case.status = s(TIMEOUT);
        case.message = s("prover timed out");
        return;
    }
    let result_of = |plan: &str| workdir.join(format!("{}.result", plan.strip_suffix(".json").unwrap_or(plan)));
    let result = result_of(json_name);
    if asked != json_name {
        // The prover names its answer after the file it was given. The case's answer is under the
        // case's own name, where every reader of a kept directory looks for it.
        let _ = std::fs::rename(result_of(&asked), &result);
    }
    read_result(case, &result, &qr);
}

/// The suffix of the copy of a plan that QED is asked about, when it is not the plan itself:
/// `<stem>.qed.json` beside `<stem>.json`.
const QED_PLAN_SUFFIX: &str = ".qed.json";

/// The name, in `workdir`, of the plan QED is asked about in place of `json_name`: `json_name`
/// itself, or a copy of it, written here, in which the arithmetic of a `numeric` is a function
/// ([`uninterpret_real_arithmetic`]). `Err` says why QED cannot be asked at all.
///
/// A MySQL plan is handed over as it is: its REAL is a `DECIMAL`, which has no `NaN` and no
/// infinity, and the frontend refuses the pair whose decimals MySQL would round
/// (docs/SOUNDNESS.md). A plan that names no dialect is PostgreSQL's, as it is to every prover.
///
/// The plan the frontend wrote is left as it is: it is what the other provers read, and what
/// `--keep` keeps under the case's name.
fn qed_plan(dialect: crate::Dialect, workdir: &Path, json_name: &str) -> Result<String, String> {
    let as_written = || Ok(json_name.to_string());
    if dialect.pick(ByDialect { postgres: false, mysql: true, sqlite: true }) {
        return as_written();
    }
    // A plan that is not there to read is the prover's to complain about, as it was.
    let Ok(text) = std::fs::read_to_string(workdir.join(json_name)) else { return as_written() };
    // No node is typed REAL without the word, so most plans are not parsed a second time.
    if !text.contains("\"REAL\"") {
        return as_written();
    }
    let mut plan = match serde_json::from_str::<Value>(&text) {
        Ok(plan) => plan,
        // Past `serde_json`'s nesting limit, as in [`bag_set_op_in_text`], QED may still read the
        // plan: withholding it can only cost a proof, and handing it over as written could be a
        // false one.
        Err(e) if e.to_string().contains("recursion limit") => {
            return Err(s("the plan has a REAL in it and is nested too deep to be rewritten for QED, \
                          which reads REAL arithmetic as the real numbers'"));
        }
        // What is not JSON is no plan to QED either.
        Err(_) => return as_written(),
    };
    if !uninterpret_real_arithmetic(&mut plan) {
        return as_written();
    }
    let asked = format!("{}{QED_PLAN_SUFFIX}", json_name.strip_suffix(".json").unwrap_or(json_name));
    std::fs::write(workdir.join(&asked), plan.to_string())
        .map_err(|e| format!("cannot write {asked}, the plan QED is asked about: {e}"))?;
    Ok(asked)
}

/// The arithmetic operators the IR keeps native over a REAL, and the name each has in the
/// frontend's uninterpreted `q_arith_<op>_<left>_<right>` functions (`types::make_arith`).
const REAL_ARITHMETIC: [(&str, &str); 5] = [("+", "add"), ("-", "sub"), ("*", "mul"), ("/", "div"), ("%", "mod")];

/// Makes every arithmetic node typed REAL in `plan` an uninterpreted function, and says whether
/// there was one (#234).
///
/// A REAL is a Postgres `numeric`, which holds `NaN`, `Infinity` and `-Infinity`
/// (docs/SOUNDNESS.md), and the frontend keeps `+`, `-`, `*` and `%` over one native.
/// `sqleq-solver` and `sqleq-cvc5` read such a node, in their own translations, as a function of
/// which they know only what holds of those three values too. QED reads the plan as it is
/// written, and a native REAL `+` is to it addition over the real numbers, where `x * 0 = 0`,
/// `x - x = 0` and `x + 1 > x` hold: it proved `WHERE amt + 1 > amt` equal to
/// `WHERE amt IS NOT NULL`, which differ on a `NaN`. So the plan QED is asked about spells each
/// such node as the function the frontend would have named had it not kept the operator:
/// `q_arith_add_real_integer`, of which QED knows nothing but that equal arguments give equal
/// results. What is kept is that `+` and `*` commute: their operands are put in one order, by their
/// text, before the node is named after their types.
///
/// A node is an object with an `operator`, a `type` and operands. A literal is one too, with no
/// operand (`'+'` is `{"operator": "+", "operand": [], "type": "VARCHAR"}`), and is left alone.
fn uninterpret_real_arithmetic(plan: &mut Value) -> bool {
    let fields = match plan {
        Value::Array(items) => return items.iter_mut().fold(false, |any, v| uninterpret_real_arithmetic(v) | any),
        Value::Object(fields) => fields,
        _ => return false,
    };
    // Operands first, so that the order of a sum's operands is the order of what QED will read.
    let any = fields.values_mut().fold(false, |any, v| uninterpret_real_arithmetic(v) | any);
    let op = fields.get("operator").and_then(Value::as_str);
    let Some(&(_, name)) = op.and_then(|op| REAL_ARITHMETIC.iter().find(|(native, _)| *native == op)) else {
        return any;
    };
    if fields.get("type").and_then(Value::as_str) != Some("REAL") {
        return any;
    }
    let Some(Value::Array(operand)) = fields.get_mut("operand") else { return any };
    if operand.is_empty() {
        return any;
    }
    if matches!(name, "add" | "mul") {
        operand.sort_by_cached_key(Value::to_string);
    }
    // The one operator of one operand is the sign, `- x`.
    let name = if name == "sub" && operand.len() == 1 { "neg" } else { name };
    let mut symbol = format!("q_arith_{name}");
    for o in operand.iter() {
        let ty = o.get("type").and_then(Value::as_str).unwrap_or("unknown").to_lowercase();
        symbol.push('_');
        symbol.extend(ty.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }));
    }
    fields.insert(s("operator"), Value::String(symbol));
    true
}

/// The IR nodes QED's IR has no reading of: the bag set operations.
const BAG_SET_OPS: [&str; 2] = ["intersectAll", "exceptAll"];

/// The first of the plan's `intersectAll` and `exceptAll` nodes, in the plan at `path`.
fn bag_set_op(path: &Path) -> Option<&'static str> {
    bag_set_op_in_text(&std::fs::read_to_string(path).ok()?)
}

/// The first bag set operation of a plan's text. A node is an object key, and a string value can
/// spell the same name, as a literal `'exceptAll'` or a table named `exceptAll` does, so the plan is
/// read as JSON and only its keys are matched. A plan `serde_json` will not read, past its nesting
/// limit, is matched on the quoted name anywhere in the text instead: that can only withhold from
/// QED a plan it could have read, never hand it one it cannot.
fn bag_set_op_in_text(text: &str) -> Option<&'static str> {
    match serde_json::from_str::<Value>(text) {
        Ok(plan) => bag_set_op_in(&plan),
        Err(_) => BAG_SET_OPS.into_iter().find(|node| text.contains(&format!("\"{node}\""))),
    }
}

/// The first bag set operation among the object keys of `v`, depth first.
fn bag_set_op_in(v: &Value) -> Option<&'static str> {
    match v {
        Value::Object(fields) => fields.iter().find_map(|(key, value)| {
            BAG_SET_OPS.into_iter().find(|node| key == node).or_else(|| bag_set_op_in(value))
        }),
        Value::Array(items) => items.iter().find_map(bag_set_op_in),
        _ => None,
    }
}

/// The last 600 characters of the prover's stdout and of its stderr: what tells one crash from
/// another (docs/INTERNALS.md has the taxonomy).
fn crash_tail(qr: &crate::check::proc::Run) -> String {
    let last = |t: &str| {
        let n = t.chars().count();
        t.chars().skip(n.saturating_sub(600)).collect::<String>()
    };
    format!("{}\n--- stderr ---\n{}", last(qr.out.trim_end()), last(qr.err.trim_end()))
}

/// The prover's verdict: its `.result` file when it wrote one, else what it printed.
pub fn read_result(case: &mut Case, result_path: &Path, qr: &crate::check::proc::Run) {
    let stats = std::fs::read_to_string(result_path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| Value::Object(Default::default()));
    let flag = |k: &str| stats.get(k).is_some_and(truthy);
    if stats.as_object().is_some_and(|o| !o.is_empty()) {
        case.complete_fragment = flag("complete_fragment");
        case.smt_timed_out = flag("smt_timed_out");
        case.nontrivial_perms = flag("nontrivial_perms");
        if flag("panicked") {
            case.status = s(PANIC);
            case.message = s("prover panicked");
            (case.q_tail, case.q_rc) = (crash_tail(qr), Some(qr.rc));
        } else if flag("provable") {
            case.status = s(PROVABLE);
        } else {
            case.status = s(UNPROVABLE);
        }
    } else if qr.out.contains("is provable for") && !qr.out.contains("is not provable for") {
        // No .result written: infer from stdout, else treat as panic/error.
        case.status = s(PROVABLE);
    } else if qr.out.contains("is not provable for") {
        case.status = s(UNPROVABLE);
    } else if qr.rc != 0 {
        case.status = s(PANIC);
        (case.q_tail, case.q_rc) = (crash_tail(qr), Some(qr.rc));
        let text = if qr.err.is_empty() { &qr.out } else { &qr.err };
        let msg: String = text.trim().chars().take(400).collect();
        case.message = if msg.is_empty() { format!("prover exit {}", qr.rc) } else { msg };
    } else {
        case.status = s(ERROR);
        case.message = s("no .result and no verdict on stdout");
    }
    // The prover compares two bags: where a query ends in an `ORDER BY` the frontend does not
    // show the same on both sides, its proof is of the rows and not of the two lists (#474).
    if case.status == PROVABLE && case.unordered() {
        case.status = s(PROVABLE_UNORDERED);
    }
    case.stats = stats;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_refusal_knows_all_four_kinds() {
        assert_eq!(classify_refusal("PARSE ERROR: x").0, "parse");
        assert_eq!(classify_refusal("unsupported: x").0, "unsupported");
        assert_eq!(classify_refusal("parameter-misaligned: arity").0, "parameter-misaligned");
        assert_eq!(classify_refusal("unresolved column x").0, "schema");
        assert_eq!(classify_refusal("").1, "frontend produced no JSON output");
    }

    /// A file under the system's temporary directory, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn holding(name: &str, text: &str) -> Scratch {
            let path = std::env::temp_dir().join(format!("sqleq-case-{}-{name}", std::process::id()));
            std::fs::write(&path, text).expect("writes");
            Scratch(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    fn a_plans_head_says_its_dialect_and_what_the_frontend_found_about_the_order() {
        use crate::{Dialect, Order, Unordered};
        let rows = [
            (r#"{"schemas": [], "queries": []}"#, Dialect::Postgres, None),
            (r#"{"schemas": [], "order": {"finding": "same"}}"#, Dialect::Postgres, Some(Order::Same)),
            (
                r#"{"order": {"finding": "unordered", "reason": "one-side"}, "dialect": "mysql"}"#,
                Dialect::MySql,
                Some(Order::Unordered(Unordered::OneSide)),
            ),
            (
                r#"{"queries": [{"deep": [[[[1]]]]}], "order": {"finding": "unordered", "reason": "differs"}}"#,
                Dialect::Postgres,
                Some(Order::Unordered(Unordered::Differs)),
            ),
            // A field this build does not read is never the same order.
            (r#"{"order": "sorted"}"#, Dialect::Postgres, Some(Order::Unordered(Unordered::NotCompared))),
            ("not a plan", Dialect::Postgres, None),
        ];
        for (i, (text, dialect, order)) in rows.into_iter().enumerate() {
            let plan = Scratch::holding(&format!("head-{i}.json"), text);
            assert_eq!(plan_head(&plan.0), Ok((dialect, order, crate::ir::Binding::Index)), "{text}");
        }
    }

    #[test]
    fn a_plan_head_says_the_binding_the_plan_is_lowered_under() {
        use crate::ir::Binding;
        let plan = Scratch::holding("bound.json", r#"{"queries": [{"deep": [[[[1]]]]}], "binding": "gather"}"#);
        assert_eq!(plan_head(&plan.0), Ok((crate::Dialect::Postgres, None, Binding::Gather)));
        // A binding this build has no name for leaves the case with no plan to ask about: what a
        // proof of it would say of the pair is not known.
        for unread in [r#"{"binding": "scatter"}"#, r#"{"binding": 1}"#, r#"{"binding": null}"#] {
            let plan = Scratch::holding("unread.json", unread);
            let e = plan_head(&plan.0).unwrap_err();
            assert!(e.contains("a binding this build does not read"), "{unread}: {e}");
        }
    }

    #[test]
    fn every_claim_on_a_plan_lowered_under_the_gather_rule_says_so() {
        let mut case = Case::new("x", "x.sql");
        assert_eq!(case.claim("proved"), "proved");
        case.binding = crate::ir::Binding::Gather;
        assert!(case.gathered());
        assert_eq!(case.claim("proved"), "proved-gather");
        assert_eq!(case.claim("emit-reflexive"), "emit-reflexive-gather");
        // The rule is stated of two INSERTs, which return no list: the binding is what the word
        // says, whatever else the case holds.
        case.order = Some(crate::Order::Unordered(crate::Unordered::Differs));
        assert_eq!(case.claim("proved"), "proved-gather");
    }

    #[test]
    fn a_qed_proof_of_a_pair_whose_order_is_not_shown_the_same_is_of_the_rows() {
        use crate::{Order, Unordered};
        let run = |out: &str| crate::check::proc::Run { out: out.to_string(), ..Default::default() };
        let result = Scratch::holding("result.json", r#"{"provable": true}"#);
        let none = Path::new("/nonexistent/sqleq.result");
        let rows = [
            (None, PROVABLE, true),
            (Some(Order::Same), PROVABLE, true),
            (Some(Order::Unordered(Unordered::Differs)), PROVABLE_UNORDERED, false),
            (Some(Order::Unordered(Unordered::OneSide)), PROVABLE_UNORDERED, false),
            (Some(Order::Unordered(Unordered::NotCompared)), PROVABLE_UNORDERED, false),
        ];
        for (order, status, proved) in rows {
            // From the prover's `.result`, and from what it printed where it wrote none.
            for (path, printed) in [(result.0.as_path(), ""), (none, "the pair is provable for x")] {
                let mut case = Case::new("x", "x.sql");
                case.order = order;
                read_result(&mut case, path, &run(printed));
                assert_eq!(case.status, status, "{order:?}");
                assert_eq!(case.proved_by("qed"), proved, "{order:?}");
            }
        }
        // What is no proof is what it was.
        let mut case = Case::new("x", "x.sql");
        case.order = Some(Order::Unordered(Unordered::Differs));
        read_result(&mut case, none, &run("the pair is not provable for x"));
        assert_eq!(case.status, UNPROVABLE);
        assert!(STATUS_ORDER.contains(&PROVABLE_UNORDERED));
        assert!(status_rank(PROVABLE) < status_rank(PROVABLE_UNORDERED));
        assert!(status_rank(PROVABLE_UNORDERED) < status_rank(UNPROVABLE));
    }

    #[test]
    fn a_case_writes_its_order_as_the_plan_spells_it() {
        use crate::{Order, Unordered};
        let mut case = Case::new("x", "x.sql");
        let row = |case: &Case| serde_json::to_value(case).expect("serializes");
        assert!(row(&case).get("order").is_none());
        case.order = Some(Order::Unordered(Unordered::OneSide));
        assert_eq!(row(&case)["order"], serde_json::json!({"finding": "unordered", "reason": "one-side"}));
        assert_eq!(case.claim("proved"), "proved-unordered");
        case.order = Some(Order::Same);
        assert_eq!(row(&case)["order"], serde_json::json!({"finding": "same"}));
        assert_eq!(case.claim("proved"), "proved");
    }

    #[test]
    fn slugs_name_files() {
        assert_eq!(ss_slug("dir/a b.sql"), "dir_a_b.sql");
        assert_eq!(ss_slug("a//b"), "a_b");
        assert_eq!(ss_slug(""), "case");
    }

    #[test]
    fn a_bag_set_op_is_an_object_key_not_a_string_value() {
        let node = r#"{"queries":[{"project":{"source":{"exceptAll":[{"scan":0},{"scan":1}]}}}]}"#;
        assert_eq!(bag_set_op_in_text(node), Some("exceptAll"));
        let nested = r#"{"queries":[{"filter":{"source":{"distinct":{"intersectAll":[{"scan":0},{"scan":0}]}}}}]}"#;
        assert_eq!(bag_set_op_in_text(nested), Some("intersectAll"));
        // `WHERE s = 'exceptAll'`: the literal is a string value, and the plan is QED's to read
        let literal = r#"{"queries":[{"filter":{"condition":{"operator":"=","operand":[{"column":0},{"operator":"exceptAll","operand":[],"type":"VARCHAR"}]},"source":{"scan":0}}}],"schemas":[{"name":"intersectAll"}]}"#;
        assert_eq!(bag_set_op_in_text(literal), None);
        // a plan that does not parse falls back to the text, which withholds it
        assert_eq!(bag_set_op_in_text(r#"{"exceptAll": ["#), Some("exceptAll"));
    }

    /// `text` as QED is asked about it, and whether that is another plan than `text`.
    fn for_qed(text: &str) -> (Value, bool) {
        let mut plan: Value = serde_json::from_str(text).unwrap();
        let changed = uninterpret_real_arithmetic(&mut plan);
        (plan, changed)
    }

    const AMT: &str = r#"{"column": 3, "type": "REAL"}"#;
    const N: &str = r#"{"column": 1, "type": "INTEGER"}"#;

    fn node(op: &str, operands: &[&str], ty: &str) -> String {
        format!(r#"{{"operator": "{op}", "operand": [{}], "type": "{ty}"}}"#, operands.join(", "))
    }

    #[test]
    fn numeric_arithmetic_is_a_function_to_qed() {
        // `amt * 0`, `amt - amt` and `amt % n`: each a function named after the operand types
        let zero = r#"{"operator": "0", "operand": [], "type": "INTEGER"}"#;
        for (op, operands, symbol) in [
            ("*", [AMT, zero], "q_arith_mul_real_integer"),
            ("-", [AMT, AMT], "q_arith_sub_real_real"),
            ("%", [AMT, N], "q_arith_mod_real_integer"),
            ("/", [N, AMT], "q_arith_div_integer_real"),
        ] {
            let (plan, changed) = for_qed(&node(op, &operands, "REAL"));
            assert!(changed, "{op}");
            assert_eq!(plan["operator"], symbol);
            assert_eq!(plan["type"], "REAL");
            let kept: Vec<Value> = operands.iter().map(|o| serde_json::from_str(o).unwrap()).collect();
            let got = plan["operand"].as_array().unwrap();
            assert!(kept.iter().all(|o| got.contains(o)) && got.len() == 2, "{op}: {plan}");
        }
        // the sign of a numeric
        assert_eq!(for_qed(&node("-", &[AMT], "REAL")).0["operator"], "q_arith_neg_real");
    }

    #[test]
    fn a_numeric_sum_and_product_still_commute_to_qed() {
        for op in ["+", "*"] {
            let (one, _) = for_qed(&node(op, &[AMT, N], "REAL"));
            let (other, _) = for_qed(&node(op, &[N, AMT], "REAL"));
            assert_eq!(one, other, "{op}");
        }
        // and a difference does not
        let (one, _) = for_qed(&node("-", &[AMT, N], "REAL"));
        let (other, _) = for_qed(&node("-", &[N, AMT], "REAL"));
        assert_ne!(one, other);
        assert_eq!(one["operand"][0]["type"], "REAL");
        // nested: `(amt + n) * amt` against `amt * (n + amt)`
        let (one, _) = for_qed(&node("*", &[&node("+", &[AMT, N], "REAL"), AMT], "REAL"));
        let (other, _) = for_qed(&node("*", &[AMT, &node("+", &[N, AMT], "REAL")], "REAL"));
        assert_eq!(one, other);
        assert!(!one.to_string().contains(r#""+""#) && !one.to_string().contains(r#""*""#), "{one}");
    }

    #[test]
    fn what_is_not_numeric_arithmetic_is_left_to_qed_as_written() {
        // integer arithmetic, a comparison of numerics, a literal `'+'`, a numeric literal
        for text in [
            node("+", &[N, N], "INTEGER"),
            node(">", &[AMT, N], "BOOLEAN"),
            node("+", &[], "VARCHAR"),
            node("1.5", &[], "REAL"),
            node("q_arith_div_real_real", &[AMT, AMT], "REAL"),
        ] {
            let before: Value = serde_json::from_str(&text).unwrap();
            let (plan, changed) = for_qed(&text);
            assert!(!changed, "{text}");
            assert_eq!(plan, before);
        }
        // one numeric sum deep inside a plan is found, and nothing else moves
        let plan = format!(
            r#"{{"schemas": [], "queries": [{{"filter": {{"condition": {}, "source": {{"scan": 0}}}}}}, {{"scan": 0}}]}}"#,
            node(">", &[&node("+", &[AMT, N], "REAL"), N], "BOOLEAN")
        );
        let (after, changed) = for_qed(&plan);
        assert!(changed);
        let sum = &after["queries"][0]["filter"]["condition"]["operand"][0];
        assert_eq!(sum["operator"], "q_arith_add_integer_real");
        assert_eq!(after["queries"][0]["filter"]["condition"]["operator"], ">");
        assert_eq!(after["queries"][1], serde_json::json!({"scan": 0}));
    }

    #[test]
    fn qed_is_asked_about_a_copy_only_of_a_postgres_plan_with_numeric_arithmetic() {
        let dir = crate::check::util::make_temp_dir("sqleq-qed-plan-").unwrap();
        let write = |text: &str| std::fs::write(dir.join("p.json"), text).unwrap();
        let sum = format!(r#"{{"schemas": [], "queries": [{{"filter": {{"condition": {}}}}}]}}"#, node("+", &[AMT, N], "REAL"));
        let pg = crate::Dialect::Postgres;

        write(&sum);
        assert_eq!(qed_plan(pg, &dir, "p.json").as_deref(), Ok("p.qed.json"));
        let copy = std::fs::read_to_string(dir.join("p.qed.json")).unwrap();
        assert!(copy.contains("q_arith_add_integer_real") && !copy.contains(r#""+""#), "{copy}");
        assert_eq!(std::fs::read_to_string(dir.join("p.json")).unwrap(), sum, "the plan itself is not touched");

        // MySQL's REAL is a DECIMAL, which has no NaN: the plan as written
        assert_eq!(qed_plan(crate::Dialect::MySql, &dir, "p.json").as_deref(), Ok("p.json"));
        // a REAL column and no arithmetic over it
        write(&format!(r#"{{"queries": [{AMT}]}}"#));
        assert_eq!(qed_plan(pg, &dir, "p.json").as_deref(), Ok("p.json"));
        // no REAL at all, and a plan that is not there
        write(r#"{"queries": [{"scan": 0}]}"#);
        assert_eq!(qed_plan(pg, &dir, "p.json").as_deref(), Ok("p.json"));
        assert_eq!(qed_plan(pg, &dir, "absent.json").as_deref(), Ok("absent.json"));
        // a plan with a REAL that cannot be read here is not QED's to answer
        write(&format!("{}{AMT}{}", "[".repeat(200), "]".repeat(200)));
        assert!(qed_plan(pg, &dir, "p.json").unwrap_err().contains("nested too deep"));
        // and what is not JSON is the prover's to complain about
        write(&format!("{AMT} + {AMT}"));
        assert_eq!(qed_plan(pg, &dir, "p.json").as_deref(), Ok("p.json"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
