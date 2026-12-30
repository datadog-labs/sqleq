// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! Rung 2½: congruence of two terms under bag semantics, with Z3 deciding their 0/1 parts.
//!
//! Rung 2 compares two normalized terms up to renaming, and rung 3 hands Z3 only terms whose every
//! sum sits under a squash. A query without `DISTINCT` has a sum at the top, so two such queries
//! that say the same thing in two ways -- `x IS NULL OR x IS NULL` and `x IS NULL`, an `IN` list a
//! disjunction already implies, an `UPDATE` that skips rows whose value would not change -- reach
//! Z3 nowhere. This rung matches the two terms' structure and asks Z3 only about the parts a
//! solver can decide:
//!
//! * **Two sums** match when some bijection of their bound vars (same widths, guarded by the same
//!   tables) makes their bodies match. Under it the two bodies speak about the same rows.
//! * **Two sums of terms** match when their summands match one to one. Failing that, they match
//!   when every summand is a sum over the same rows and the two sides count the same at each row
//!   (`Congruence::pointwise`): each summand is renamed to the first one's vars, the factors that
//!   are not 0/1 are then the same in all of them, and Z3 proves `ctx ⇒ Σ_i [∧B_i] = Σ_j [∧B_j]`
//!   over the integers. That is a `CASE` against the `UNION ALL` of its branches, one split of a
//!   table against another, and an `UPDATE` against the rows it writes beside the rows it leaves.
//!   A summand the normalizer wrote without its sum is read back as one first
//!   (`Congruence::scan`): a factor moved out of the sum, and a branch of whole rows, `t(out)`.
//! * **Two products** match when their factors that are not 0/1 (table atoms, nested sums, values)
//!   match one to one, and their 0/1 factors (predicates, squashes, negations) agree wherever the
//!   others are non-zero: Z3 proves `ctx ⇒ (∧B_A ⇔ ∧B_B)`, where `ctx` says each matched table atom
//!   holds its row.
//!
//! Matched products are equal at every assignment of their vars: where the shared factors are zero
//! both are, and elsewhere their 0/1 parts are equal. Matched sums of pointwise-equal bodies are
//! equal, and so are matched sums of terms. Summands compared row by row are `m · B_i` with one `m`,
//! so each side is `m · Σ B_i`, and the two are equal where `m` is zero or the integer sums are.
//! The claim is pointwise, and nothing it cannot pair is proved: a different number of tables, a
//! predicate that changes how often a row is counted (a join without a key), or a value only one
//! side reads leaves the pair to the rungs above.
//!
//! Inside a 0/1 part, a value-position sum (an aggregate, a scalar subquery) is paired with one on
//! the other side by the same matching, which proves the two equal at every assignment of the
//! columns they read, and a pair is then one uninterpreted function of those columns. The encoding
//! also reads `CASE`, `COALESCE` and NULL sentinels as selections, and gives every row the facts
//! its table promises ([`crate::solver::smt`]). A selection whose guard is a sum of 0/1 terms is
//! read as one under an obligation of its own, so a question that fails with such a guard read is
//! asked once more without that reading (`Congruence::equal_counts`).

use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use z3::ast::{Bool, Int};
use z3::SatResult;

use crate::solver::normalize::is_zero_one;
use crate::solver::setsolver::{solver, TIMEOUT_MS};
use crate::solver::smt::{free_columns, Encoder, Facts, Side, ValueSums};
use crate::solver::translate::OUT_VAR_ID;
use crate::solver::uterm::{PredKind, UConst, UTerm, UVar};

/// Z3 calls one pair may make. Running out answers "not proved", which is sound.
const MAX_CALLS: usize = 64;
/// Bijections tried for one pair of sums.
const MAX_BIJECTIONS: usize = 24;
/// Matching steps for one pair.
const MAX_STEPS: usize = 200_000;
/// How long after its ladder starts a pair may still be in this rung, both attempts together. The
/// proofs it finds take well under a second; a pair whose normalization alone runs past this is
/// left to the rungs above.
pub const BUDGET: Duration = Duration::from_secs(5);
/// Terms larger than this (as trees) are not encoded: the encoding walks shared subterms once per
/// occurrence.
const MAX_TREE: usize = 100_000;
/// The right side's bound vars are moved past this, so the two sides' ids never meet.
const OFFSET: u32 = 1 << 30;
/// Ids no term holds, for renaming a summand's vars to another's in two steps.
const SCRATCH: u32 = 1 << 31;
/// The var that stands for the row of a summand that binds none ([`Congruence::scan`]).
const WHOLE_ROW: u32 = SCRATCH + OFFSET;

/// Whether the two normalized terms are equal on every database, as the matching above shows.
/// `false` is "not proved", never a disproof. `facts` are the schemas' row facts; past `deadline`
/// the rung gives up.
pub fn prove(
    a: &UTerm,
    widths_a: &HashMap<u32, usize>,
    b: &UTerm,
    widths_b: &HashMap<u32, usize>,
    facts: &Facts,
    deadline: Instant,
) -> bool {
    let bound = |w: &HashMap<u32, usize>| w.keys().all(|id| *id == OUT_VAR_ID || *id < OFFSET);
    if !bound(widths_a) || !bound(widths_b) || widths_a.get(&OUT_VAR_ID) != widths_b.get(&OUT_VAR_ID) {
        return false;
    }
    if Instant::now() >= deadline || a.tree_size(MAX_TREE + 1) > MAX_TREE || b.tree_size(MAX_TREE + 1) > MAX_TREE {
        return false;
    }
    let b = shift(b);
    let mut widths = widths_a.clone();
    widths.extend(widths_b.iter().filter(|(id, _)| **id != OUT_VAR_ID).map(|(id, w)| (id + OFFSET, *w)));
    if let Some(w) = widths.get(&OUT_VAR_ID).copied() {
        widths.insert(WHOLE_ROW, w);
    }
    Congruence { widths, facts, calls: 0, steps: 0, deadline }.congruent(a, &b)
}

/// `t` with every bound var moved past [`OFFSET`]; the output var stays.
fn shift(t: &UTerm) -> UTerm {
    type Memo = HashMap<*const UTerm, Rc<UTerm>>;
    fn var(v: &UVar) -> UVar {
        match v {
            UVar::Base(id) if *id == OUT_VAR_ID => v.clone(),
            UVar::Base(id) => UVar::Base(id + OFFSET),
            UVar::Proj { index, base } => UVar::Proj { index: *index, base: Box::new(var(base)) },
        }
    }
    fn rc(c: &Rc<UTerm>, memo: &mut Memo) -> Rc<UTerm> {
        if let Some(done) = memo.get(&Rc::as_ptr(c)) {
            return done.clone();
        }
        let done = Rc::new(go(c, memo));
        memo.insert(Rc::as_ptr(c), done.clone());
        done
    }
    fn go(t: &UTerm, memo: &mut Memo) -> UTerm {
        match t {
            UTerm::Const(_) => t.clone(),
            UTerm::Var(v) => UTerm::Var(var(v)),
            UTerm::Table { name, var: v } => UTerm::Table { name: name.clone(), var: var(v) },
            UTerm::Pred { kind, args } => UTerm::Pred { kind: *kind, args: args.iter().map(|a| go(a, memo)).collect() },
            UTerm::Func { name, args } => UTerm::Func { name: name.clone(), args: args.iter().map(|a| go(a, memo)).collect() },
            UTerm::Add(ts) => UTerm::Add(ts.iter().map(|c| rc(c, memo)).collect()),
            UTerm::Mul(ts) => UTerm::Mul(ts.iter().map(|c| rc(c, memo)).collect()),
            UTerm::Squash(c) => UTerm::Squash(rc(c, memo)),
            UTerm::Neg(c) => UTerm::Neg(rc(c, memo)),
            UTerm::Sum { vars, body } => UTerm::Sum { vars: vars.iter().map(var).collect(), body: rc(body, memo) },
        }
    }
    go(t, &mut Memo::new())
}

/// A product's factors; any other term is a product of one.
fn factors(t: &UTerm) -> Vec<UTerm> {
    match t {
        UTerm::Mul(fs) => fs.iter().map(|f| (**f).clone()).collect(),
        other => vec![other.clone()],
    }
}

/// Per bound var of a sum, the tables its body guards it by (a table atom over it, squashed or not,
/// among the body's factors): two vars can stand for the same rows only if these agree.
fn guards(ids: &[u32], body: &UTerm) -> HashMap<u32, Vec<String>> {
    let mut out: HashMap<u32, Vec<String>> = ids.iter().map(|id| (*id, Vec::new())).collect();
    for f in factors(body) {
        let atom = match &f {
            UTerm::Squash(c) => (**c).clone(),
            other => other.clone(),
        };
        if let UTerm::Table { name, var: UVar::Base(id) } = atom {
            if let Some(names) = out.get_mut(&id) {
                names.push(name);
            }
        }
    }
    out.values_mut().for_each(|names| names.sort());
    out
}

/// A summand as [`Congruence::pointwise`] compares it: its 0/1 factors, and the rest.
type Summand = (Vec<UTerm>, Vec<UTerm>);
/// The vars a summand sums over, each with its width and the tables that guard it
/// ([`Congruence::scan`]).
type Rows = Vec<(u32, (Option<usize>, Vec<String>))>;

/// Whether base var `id` occurs in `t`, bound or not.
fn mentions(t: &UTerm, id: u32) -> bool {
    fn var(v: &UVar, id: u32) -> bool {
        match v {
            UVar::Base(b) => *b == id,
            UVar::Proj { base, .. } => var(base, id),
        }
    }
    match t {
        UTerm::Const(_) => false,
        UTerm::Var(v) | UTerm::Table { var: v, .. } => var(v, id),
        UTerm::Pred { args, .. } | UTerm::Func { args, .. } => args.iter().any(|a| mentions(a, id)),
        UTerm::Add(cs) | UTerm::Mul(cs) => cs.iter().any(|c| mentions(c, id)),
        UTerm::Squash(c) | UTerm::Neg(c) => mentions(c, id),
        UTerm::Sum { vars, body } => vars.iter().any(|v| var(v, id)) || mentions(body, id),
    }
}

/// The sums `ts` read in value positions (aggregates, scalar subqueries), not those inside them.
fn value_sums(ts: &[UTerm]) -> Vec<UTerm> {
    fn go(t: &UTerm, value: bool, out: &mut Vec<UTerm>) {
        match t {
            UTerm::Sum { .. } if value => {
                if !out.contains(t) {
                    out.push(t.clone());
                }
            }
            UTerm::Sum { body, .. } => go(body, false, out),
            UTerm::Pred { args, .. } | UTerm::Func { args, .. } => args.iter().for_each(|a| go(a, true, out)),
            UTerm::Add(cs) | UTerm::Mul(cs) => cs.iter().for_each(|c| go(c, value, out)),
            UTerm::Squash(c) | UTerm::Neg(c) => go(c, false, out),
            UTerm::Const(_) | UTerm::Var(_) | UTerm::Table { .. } => {}
        }
    }
    let mut out = Vec::new();
    ts.iter().for_each(|t| go(t, false, &mut out));
    out
}

/// The empty bag.
const ZERO: UTerm = UTerm::Const(UConst::Int(0));

struct Congruence<'f> {
    widths: HashMap<u32, usize>,
    facts: &'f Facts,
    calls: usize,
    steps: usize,
    deadline: Instant,
}

impl Congruence<'_> {
    fn spent(&self) -> bool {
        self.steps > MAX_STEPS || self.calls >= MAX_CALLS || Instant::now() >= self.deadline
    }

    fn congruent(&mut self, a: &UTerm, b: &UTerm) -> bool {
        self.steps += 1;
        if self.spent() {
            return false;
        }
        if a == b {
            return true;
        }
        if *b == ZERO {
            return self.vanishes(a);
        }
        if *a == ZERO {
            return self.vanishes(b);
        }
        match (a, b) {
            (UTerm::Sum { vars: va, body: ba }, UTerm::Sum { vars: vb, body: bb }) => self.sum(va, ba, vb, bb),
            (UTerm::Add(xs), UTerm::Add(ys)) => self.summands(xs, ys),
            (UTerm::Add(xs), _) => self.summands(xs, &[Rc::new(b.clone())]),
            (_, UTerm::Add(ys)) => self.summands(&[Rc::new(a.clone())], ys),
            _ => self.product(&factors(a), &factors(b)),
        }
    }

    /// Whether `t` is 0 on every database: a sum whose body is, a sum of terms each of which is, or
    /// a product with such a factor, or whose 0/1 factors cannot all hold at once (as Z3 decides,
    /// given its table atoms, as [`Congruence::product`] asks). An empty range is the usual case:
    /// `x < 1 AND x > 1` holds of no row, so the rows it keeps sum to 0.
    fn vanishes(&mut self, t: &UTerm) -> bool {
        self.steps += 1;
        if self.spent() {
            return false;
        }
        match t {
            UTerm::Const(UConst::Int(n)) => *n == 0,
            UTerm::Sum { body, .. } => self.vanishes(body),
            UTerm::Add(ts) => ts.iter().all(|s| self.vanishes(s)),
            _ => {
                let (bx, mx): (Vec<UTerm>, Vec<UTerm>) = factors(t).into_iter().partition(is_zero_one);
                if mx.iter().any(|m| matches!(m, UTerm::Sum { .. } | UTerm::Add(_)) && self.vanishes(m)) {
                    return true;
                }
                if bx.is_empty() {
                    return false;
                }
                let ctx: Vec<UTerm> = mx.into_iter().filter(|m| matches!(m, UTerm::Table { .. })).collect();
                self.equivalent(&ctx, &bx, &[ZERO])
            }
        }
    }

    /// One to one, greedily: each summand of `xs` takes the first unused summand of `ys` it matches.
    /// Greedy can miss a matching that exists, never invent one. Two sums of different lengths are
    /// first rid of their summands that are 0 on every database ([`Congruence::vanishes`]).
    fn summands(&mut self, xs: &[Rc<UTerm>], ys: &[Rc<UTerm>]) -> bool {
        if xs.len() != ys.len() {
            let mut live = |ts: &[Rc<UTerm>]| -> Vec<Rc<UTerm>> { ts.iter().filter(|t| !self.vanishes(t)).cloned().collect() };
            let (xs, ys) = (live(xs), live(ys));
            return match (xs.len(), ys.len()) {
                (0, 0) => true,
                (0, _) | (_, 0) => false,
                (n, m) if n == m => self.one_to_one(&xs, &ys) || self.pointwise(&xs, &ys),
                _ => self.pointwise(&xs, &ys),
            };
        }
        self.one_to_one(xs, ys) || self.pointwise(xs, ys)
    }

    /// Two sums of terms that are not matched one to one, compared row by row: every summand a
    /// sum over the same rows, and at each of those rows the summands of one side counting what
    /// the summands of the other do. That is a `CASE` against its split into a `UNION ALL` of its
    /// branches, and one split against another: `Σ_x t(x)·[p]·[out = a] + Σ_x t(x)·[¬p]·[out = b]`
    /// is one sum over `t` with two terms at each row.
    ///
    /// The rows are those of the first summand ([`Congruence::scan`] reads each summand as a sum).
    /// Every other summand is renamed to its vars, each
    /// var to the one guarded by the same tables at the same width ([`guards`]); a summand that
    /// reads a table twice has no one such renaming, and is left alone. After it every summand is
    /// `m · Π b_i`, with `m` the factors that are not 0/1 (the table atoms) and the same in all of
    /// them, so the two sides are `m · Σ Π b_i`, and are equal where the two integer sums are
    /// wherever the atoms hold their row. Z3 is asked exactly that, of sums of 0/1 terms.
    fn pointwise(&mut self, xs: &[Rc<UTerm>], ys: &[Rc<UTerm>]) -> bool {
        self.steps += 1;
        // One summand against one is a pair of products, which `product` has compared.
        if xs.is_empty() || ys.is_empty() || xs.len() + ys.len() < 3 || self.spent() {
            return false;
        }
        let Some((rows, _)) = self.scan(&xs[0]) else { return false };
        let read = |t: &UTerm| -> Option<Summand> {
            let (vars, mut body) = self.scan(t)?;
            if vars.len() != rows.len() {
                return None;
            }
            // Through ids no term holds: a summand may name its vars as another does, in another order.
            let mut targets = Vec::with_capacity(vars.len());
            for (k, (id, guard)) in vars.iter().enumerate() {
                let (target, _) = rows.iter().find(|(_, g)| g == guard)?;
                body = body.rename_base(*id, SCRATCH + k as u32);
                targets.push(*target);
            }
            // `rename_base` renames binders too, so a row var the body still holds (one it binds
            // further in, or reads from outside) would be captured.
            if targets.iter().any(|target| mentions(&body, *target)) {
                return None;
            }
            for (k, target) in targets.into_iter().enumerate() {
                body = body.rename_base(SCRATCH + k as u32, target);
            }
            Some(factors(&body).into_iter().partition(is_zero_one))
        };
        let sides: Option<Vec<Vec<Summand>>> =
            [xs, ys].iter().map(|ts| ts.iter().map(|t| read(t)).collect()).collect();
        let Some(sides) = sides else { return false };
        // The factors that are not 0/1 are the same in every summand, in some order.
        let shared = &sides[0][0].1;
        let same = |ms: &[UTerm]| {
            let mut used = vec![false; shared.len()];
            ms.len() == shared.len()
                && ms.iter().all(|m| (0..shared.len()).find(|&k| !used[k] && shared[k] == *m).map(|k| used[k] = true).is_some())
        };
        if !sides.iter().flatten().all(|(_, ms)| same(ms)) {
            return false;
        }
        let ctx: Vec<UTerm> = shared.iter().filter(|m| matches!(m, UTerm::Table { .. })).cloned().collect();
        let products = |side: &[Summand]| -> Vec<Vec<UTerm>> { side.iter().map(|(bs, _)| bs.clone()).collect() };
        self.equal_counts(&ctx, &products(&sides[0]), &products(&sides[1]))
    }

    /// A summand `Σ_vars body` as its body and, for each var, the width and the tables that guard
    /// it. `None` where it is no such sum, a var of it is guarded by no table, or two of its vars
    /// are guarded alike: then no one renaming takes it to another summand's rows.
    ///
    /// The normalizer writes two kinds of summand without the sum, and both are read back as one:
    ///
    /// * `c · Σ_vars body` is `Σ_vars c · body`, where `c` holds none of the vars. A factor that
    ///   reads no row of the sum is moved out of it: in `SELECT id, … FROM t WHERE id > $1` the
    ///   condition is one on the output row once `out.0 = x.id` has been substituted.
    /// * `t(out) · b` is `Σ_x t(x) · [x = out] · b`. A branch that returns whole rows of a table,
    ///   as the rows an `UPDATE` leaves are, has the output row for its row, and no sum is left.
    ///   `x` is [`WHOLE_ROW`], as wide as the output row, and `[x = out]` is column by column.
    fn scan(&self, t: &UTerm) -> Option<(Rows, UTerm)> {
        let fs = factors(t);
        let mut sums = fs.iter().enumerate().filter(|(_, f)| matches!(f, UTerm::Sum { .. }));
        let (ids, body): (Vec<u32>, UTerm) = match (sums.next(), sums.next()) {
            (Some((at, UTerm::Sum { vars, body })), None) => {
                let ids: Vec<u32> = vars.iter().map(|v| if let UVar::Base(id) = v { Some(*id) } else { None }).collect::<Option<_>>()?;
                let outer: Vec<UTerm> = fs.iter().enumerate().filter(|(k, _)| *k != at).map(|(_, f)| f.clone()).collect();
                if outer.iter().any(|f| ids.iter().any(|id| mentions(f, *id))) {
                    return None;
                }
                let body = match outer.is_empty() {
                    true => (**body).clone(),
                    false => UTerm::Mul(outer.into_iter().chain(factors(body)).map(Rc::new).collect()),
                };
                (ids, body)
            }
            (None, _) => {
                let whole = |f: &UTerm| matches!(f, UTerm::Table { var: UVar::Base(id), .. } if *id == OUT_VAR_ID);
                let width = *self.widths.get(&OUT_VAR_ID)?;
                if !fs.iter().any(whole) || mentions(t, WHOLE_ROW) {
                    return None;
                }
                let row = UVar::Base(WHOLE_ROW);
                let column = |v: UVar, i: usize| UTerm::Var(UVar::proj(i as u32, v));
                let mut body: Vec<UTerm> = fs
                    .into_iter()
                    .map(|f| match f {
                        UTerm::Table { name, var: UVar::Base(id) } if id == OUT_VAR_ID => UTerm::Table { name, var: row.clone() },
                        other => other,
                    })
                    .collect();
                body.extend((0..width).map(|i| UTerm::Pred { kind: PredKind::Eq, args: vec![column(row.clone(), i), column(UVar::Base(OUT_VAR_ID), i)] }));
                (vec![WHOLE_ROW], UTerm::Mul(body.into_iter().map(Rc::new).collect()))
            }
            _ => return None,
        };
        let tables = guards(&ids, &body);
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            let guard = (self.widths.get(&id).copied(), tables.get(&id).filter(|ts| !ts.is_empty())?.clone());
            if out.iter().any(|(_, g)| *g == guard) {
                return None;
            }
            out.push((id, guard));
        }
        Some((out, body))
    }

    fn one_to_one(&mut self, xs: &[Rc<UTerm>], ys: &[Rc<UTerm>]) -> bool {
        if xs.len() != ys.len() {
            return false;
        }
        let mut used = vec![false; ys.len()];
        for x in xs {
            let Some(k) = (0..ys.len()).find(|&k| !used[k] && self.congruent(x, &ys[k])) else { return false };
            used[k] = true;
        }
        true
    }

    fn product(&mut self, xs: &[UTerm], ys: &[UTerm]) -> bool {
        let (bx, mx): (Vec<UTerm>, Vec<UTerm>) = xs.iter().cloned().partition(is_zero_one);
        let (by, my): (Vec<UTerm>, Vec<UTerm>) = ys.iter().cloned().partition(is_zero_one);
        if mx.len() != my.len() {
            return false;
        }
        let mut used = vec![false; my.len()];
        for m in &mx {
            let Some(k) = (0..my.len()).find(|&k| !used[k] && self.matches(m, &my[k])) else { return false };
            used[k] = true;
        }
        let ctx: Vec<UTerm> = mx.into_iter().filter(|m| matches!(m, UTerm::Table { .. })).collect();
        self.equivalent(&ctx, &bx, &by)
    }

    /// Two factors that are not 0/1: the same term, or two sums (of terms) that match.
    fn matches(&mut self, a: &UTerm, b: &UTerm) -> bool {
        if a == b {
            return true;
        }
        match (a, b) {
            (UTerm::Sum { vars: va, body: ba }, UTerm::Sum { vars: vb, body: bb }) => self.sum(va, ba, vb, bb),
            (UTerm::Add(xs), UTerm::Add(ys)) => self.summands(xs, ys),
            _ => false,
        }
    }

    fn sum(&mut self, va: &[UVar], ba: &UTerm, vb: &[UVar], bb: &UTerm) -> bool {
        let ids = |vs: &[UVar]| vs.iter().map(|v| if let UVar::Base(id) = v { Some(*id) } else { None }).collect::<Option<Vec<u32>>>();
        let (Some(xs), Some(ys)) = (ids(va), ids(vb)) else { return false };
        if xs.len() != ys.len() {
            return false;
        }
        let (ga, gb) = (guards(&xs, ba), guards(&ys, bb));
        let cands: Vec<Vec<u32>> = xs
            .iter()
            .map(|x| ys.iter().copied().filter(|y| self.widths.get(x) == self.widths.get(y) && ga.get(x) == gb.get(y)).collect())
            .collect();
        if cands.iter().any(Vec::is_empty) {
            return false;
        }
        let mut pick = vec![0; xs.len()];
        let mut tried = 0;
        self.assign(&xs, &cands, 0, &mut pick, &mut tried, ba, bb)
    }

    /// Tries the bijections `cands` allows, one var at a time; each complete one renames the right
    /// body's vars to the left's and compares the bodies.
    #[allow(clippy::too_many_arguments)]
    fn assign(&mut self, xs: &[u32], cands: &[Vec<u32>], k: usize, pick: &mut [u32], tried: &mut usize, ba: &UTerm, bb: &UTerm) -> bool {
        if k == xs.len() {
            *tried += 1;
            let renamed = xs.iter().zip(pick.iter()).fold(bb.clone(), |t, (x, y)| t.rename_base(*y, *x));
            return self.congruent(ba, &renamed);
        }
        for &y in &cands[k] {
            if pick[..k].contains(&y) {
                continue;
            }
            pick[k] = y;
            if self.assign(xs, cands, k + 1, pick, tried, ba, bb) {
                return true;
            }
            if *tried >= MAX_BIJECTIONS || self.spent() {
                return false;
            }
        }
        false
    }

    /// Pairs the value-position sums of the two sides, each left one with the first unused right
    /// one that reads the same columns and matches it; every sum gets a class, a pair one class.
    /// Groups the value-position sums of both sides into classes: each joins the first class whose
    /// representative it matches and reads the same columns as, or starts one. A class is one
    /// function of those columns, every member equal to its representative. Copies of one sum on one
    /// side share a class too, which a selection needs: `CASE WHEN S IS NULL … ELSE f(S)` reads `S`
    /// twice, and its guards exclude each other only if both reads are one value.
    fn pair_value_sums(&mut self, bx: &[UTerm], by: &[UTerm]) -> ValueSums {
        let mut sums = value_sums(bx);
        for s in value_sums(by) {
            if !sums.contains(&s) {
                sums.push(s);
            }
        }
        let mut classes: Vec<(UTerm, String, Vec<UTerm>)> = Vec::new();
        let mut out = ValueSums::new();
        for s in sums {
            let reads = free_columns(&s, &self.widths);
            let class = classes
                .iter()
                .find(|(rep, _, r)| *r == reads && self.congruent(rep, &s))
                .map(|(_, name, _)| name.clone());
            let name = class.unwrap_or_else(|| {
                let name = format!("s{}", classes.len());
                classes.push((s.clone(), name.clone(), reads.clone()));
                name
            });
            out.insert(s, (name, reads));
        }
        out
    }

    /// Whether `ctx ⇒ (∧bx ⇔ ∧by)` holds, together with the obligations the encoding records.
    fn equivalent(&mut self, ctx: &[UTerm], bx: &[UTerm], by: &[UTerm]) -> bool {
        self.equal_counts(ctx, &[bx.to_vec()], &[by.to_vec()])
    }

    /// Whether `ctx ⇒ Σ_i ∧xs_i = Σ_j ∧ys_j` holds, each product of 0/1 factors read as the 0 or 1
    /// it is, together with the obligations the encoding records. With one product a side that
    /// is `ctx ⇒ (∧bx ⇔ ∧by)`.
    ///
    /// Asked first with a sum of 0/1 terms read as a guard ([`Encoder::with_sum_guards`]), which is
    /// what makes a selection of one whose guard is such a sum: a `CASE` over a nullable column,
    /// whose nullness has one summand per branch. That reading owes a proof that the summands
    /// exclude each other, and the claim fails with it. So where one was read and the claim was
    /// not proved, it is asked again without: there the sum is an uninterpreted function of its
    /// summands, which proves two sides that wrote it alike.
    fn equal_counts(&mut self, ctx: &[UTerm], xs: &[Vec<UTerm>], ys: &[Vec<UTerm>]) -> bool {
        let flat = |ps: &[Vec<UTerm>]| -> Vec<UTerm> { ps.iter().flatten().cloned().collect() };
        let sums = self.pair_value_sums(&flat(xs), &flat(ys));
        match self.ask(ctx, xs, ys, &sums, true) {
            Some(Asked::Proved) => true,
            Some(Asked::Open { read_sum_guard: true }) => self.ask(ctx, xs, ys, &sums, false) == Some(Asked::Proved),
            Some(Asked::Open { read_sum_guard: false }) | None => false,
        }
    }

    /// One Z3 call for [`Congruence::equal_counts`], with sums read as guards or not. `None` where
    /// nothing was asked: the budget is spent, or a term has no encoding.
    fn ask(&mut self, ctx: &[UTerm], xs: &[Vec<UTerm>], ys: &[Vec<UTerm>], sums: &ValueSums, sum_guards: bool) -> Option<Asked> {
        if self.spent() {
            return None;
        }
        self.calls += 1;
        let enc = Encoder::new().interpreting().with_facts(self.facts.clone()).with_value_sums(sums.clone());
        let mut enc = if sum_guards { enc.with_sum_guards() } else { enc };
        // One namespace: the right side's vars were renamed apart, or to the left's they match.
        let side = Side::A;
        let all = |ts: &[UTerm], enc: &mut Encoder| -> Option<Bool> {
            let parts: Vec<Bool> = ts.iter().map(|t| enc.set(t, side, &self.widths)).collect::<Option<_>>()?;
            Some(if parts.is_empty() { Bool::from_bool(true) } else { Bool::and(&parts) })
        };
        let context = all(ctx, &mut enc)?;
        let equal = match (xs, ys) {
            ([bx], [by]) => all(bx, &mut enc)?.eq(&all(by, &mut enc)?),
            _ => {
                let (one, zero) = (Int::from_i64(1), Int::from_i64(0));
                let mut total = |ps: &[Vec<UTerm>]| -> Option<Int> {
                    let parts: Vec<Int> = ps.iter().map(|p| Some(all(p, &mut enc)?.ite(&one, &zero))).collect::<Option<_>>()?;
                    Some(Int::add(&parts))
                };
                let (a, b) = (total(xs)?, total(ys)?);
                a.eq(&b)
            }
        };
        let mut claim = enc.obligations();
        claim.push(equal);
        let left = self.deadline.saturating_duration_since(Instant::now()).as_millis().min(TIMEOUT_MS as u128) as u32;
        if left == 0 {
            return None;
        }
        let solver = solver(left)?;
        for fact in enc.background() {
            solver.assert(&fact);
        }
        solver.assert(&context);
        solver.assert(Bool::and(&claim).not());
        let proved = solver.check() == SatResult::Unsat;
        Some(if proved { Asked::Proved } else { Asked::Open { read_sum_guard: enc.read_sum_guard() } })
    }
}

/// What one Z3 call of [`Congruence::equal_counts`] came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Proved,
    /// Not proved, by an encoding that did or did not read a sum as a guard.
    Open { read_sum_guard: bool },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solver::uterm::{Order, PredKind, UConst};

    fn col(i: u32, v: u32) -> UTerm {
        UTerm::Var(UVar::proj(i, UVar::Base(v)))
    }

    fn pred(kind: PredKind, a: UTerm, b: UTerm) -> UTerm {
        UTerm::Pred { kind, args: vec![a, b] }
    }

    fn mul(fs: Vec<UTerm>) -> UTerm {
        UTerm::Mul(fs.into_iter().map(Rc::new).collect())
    }

    fn sum(v: u32, body: UTerm) -> UTerm {
        UTerm::Sum { vars: vec![UVar::Base(v)], body: Rc::new(body) }
    }

    fn table(name: &str, v: u32) -> UTerm {
        UTerm::Table { name: name.into(), var: UVar::Base(v) }
    }

    fn null() -> UTerm {
        UTerm::Const(UConst::Null)
    }

    fn widths() -> HashMap<u32, usize> {
        HashMap::from([(0, 2), (OUT_VAR_ID, 1)])
    }

    fn soon() -> Instant {
        Instant::now() + BUDGET
    }

    /// `Σ_x t(x)·[out.0 = x.0]·cond`, a bag projection of `t(a, b)` filtered on `cond`.
    fn bag(cond: UTerm) -> UTerm {
        sum(0, mul(vec![table("t", 0), pred(PredKind::Eq, col(0, OUT_VAR_ID), col(0, 0)), cond]))
    }

    #[test]
    fn a_bag_sum_whose_condition_says_the_same_thing_is_proved() {
        // `WHERE b IS NULL OR b IS NULL` against `WHERE b IS NULL`.
        let is_null = || pred(PredKind::Eq, col(1, 0), null());
        let twice = UTerm::Squash(Rc::new(UTerm::Add(vec![Rc::new(is_null()), Rc::new(is_null())])));
        assert!(prove(&bag(twice), &widths(), &bag(is_null()), &widths(), &Facts::default(), soon()));
    }

    #[test]
    fn a_different_condition_is_not() {
        let one = UTerm::Const(UConst::Int(1));
        let lt = pred(PredKind::Lt(Order::Opaque), col(1, 0), one.clone());
        let le = UTerm::Neg(Rc::new(pred(PredKind::Lt(Order::Opaque), one, col(1, 0))));
        assert!(!prove(&bag(lt), &widths(), &bag(le), &widths(), &Facts::default(), soon()));
    }

    #[test]
    fn a_table_counted_once_is_not_a_table_counted_twice() {
        let cond = pred(PredKind::Eq, col(1, 0), null());
        let twice = sum(0, mul(vec![table("t", 0), table("t", 0), pred(PredKind::Eq, col(0, OUT_VAR_ID), col(0, 0)), cond.clone()]));
        assert!(!prove(&bag(cond), &widths(), &twice, &widths(), &Facts::default(), soon()));
    }

    fn add(ts: Vec<UTerm>) -> UTerm {
        UTerm::Add(ts.into_iter().map(Rc::new).collect())
    }

    fn not(t: UTerm) -> UTerm {
        UTerm::Neg(Rc::new(t))
    }

    /// [`bag`] over the var `v`.
    fn bag_over(v: u32, cond: UTerm) -> UTerm {
        bag(cond).rename_base(0, v)
    }

    /// Widths for terms whose rows are the vars `ids`.
    fn widths_of(ids: &[u32]) -> HashMap<u32, usize> {
        ids.iter().map(|id| (*id, 2)).chain([(OUT_VAR_ID, 1)]).collect()
    }

    fn proved(a: &UTerm, b: &UTerm) -> bool {
        let w = widths_of(&[0, 1, 2, 3]);
        prove(a, &w, b, &w, &Facts::default(), soon())
    }

    #[test]
    fn a_table_split_in_two_by_a_condition_is_the_table() {
        // `WHERE b IS NULL` and `WHERE b IS NOT NULL` under `UNION ALL`, against the table: two
        // summands on one side, one on the other, each summand over a var of its own.
        let is_null = |v: u32| pred(PredKind::Eq, col(1, v), null());
        let one = UTerm::Const(UConst::Int(1));
        let whole = bag(one.clone());
        let split = add(vec![bag_over(1, is_null(1)), bag_over(2, not(is_null(2)))]);
        assert!(proved(&split, &whole));
        assert!(proved(&whole, &split));
        // And against another split of it, two summands against two that match no one to one.
        let less = |v: u32| pred(PredKind::Lt(Order::Opaque), col(1, v), one.clone());
        let other = add(vec![bag_over(0, less(0)), bag_over(3, not(less(3)))]);
        assert!(proved(&split, &other));
    }

    #[test]
    fn a_split_that_counts_a_row_twice_or_not_at_all_is_not_the_table() {
        let is_null = |v: u32| pred(PredKind::Eq, col(1, v), null());
        let one = UTerm::Const(UConst::Int(1));
        let whole = bag(one.clone());
        // Both halves keep the rows whose `b` is NULL.
        assert!(!proved(&add(vec![bag_over(1, is_null(1)), bag_over(2, one.clone())]), &whole));
        // Neither half keeps the rows whose `b` is 1.
        let is_one = |v: u32| pred(PredKind::Eq, col(1, v), one.clone());
        let neither = |v: u32| mul(vec![not(is_null(v)), not(is_one(v))]);
        assert!(!proved(&add(vec![bag_over(1, is_null(1)), bag_over(2, neither(2))]), &whole));
        // One half twice is not that half once.
        assert!(!proved(&add(vec![bag_over(1, is_null(1)), bag_over(2, is_null(2))]), &bag(is_null(0))));
        // A half that returns the other column.
        let other_column = sum(2, mul(vec![table("t", 2), pred(PredKind::Eq, col(0, OUT_VAR_ID), col(1, 2)), not(is_null(2))]));
        assert!(!proved(&add(vec![bag_over(1, is_null(1)), other_column]), &whole));
        // A half over another table of the same width.
        let elsewhere = bag_over(2, not(is_null(2)));
        let UTerm::Sum { vars, body } = elsewhere else { unreachable!() };
        let moved: Vec<UTerm> = factors(&body).into_iter().map(|f| if matches!(f, UTerm::Table { .. }) { table("s", 2) } else { f }).collect();
        let elsewhere = UTerm::Sum { vars, body: Rc::new(mul(moved)) };
        assert!(!proved(&add(vec![bag_over(1, is_null(1)), elsewhere]), &whole));
    }

    #[test]
    fn a_summand_of_whole_rows_is_a_sum_over_the_table() {
        // `t(out)·¬[out.b = NULL]`, the rows of `t` whose `b` is not NULL as the normalizer writes
        // them when every column is returned, beside `Σ_x t(x)·[out = x]·[x.b = NULL]`: the two
        // are the table, `t(out)`. So are the two halves each written without a sum.
        let w: HashMap<u32, usize> = HashMap::from([(0, 2), (1, 2), (OUT_VAR_ID, 2)]);
        let proved = |a: &UTerm, b: &UTerm| prove(a, &w, b, &w, &Facts::default(), soon());
        let is_null = |v: u32| pred(PredKind::Eq, col(1, v), null());
        let same_row = |v: u32| mul(vec![pred(PredKind::Eq, col(0, OUT_VAR_ID), col(0, v)), pred(PredKind::Eq, col(1, OUT_VAR_ID), col(1, v))]);
        let whole = table("t", OUT_VAR_ID);
        let rest = mul(vec![table("t", OUT_VAR_ID), not(is_null(OUT_VAR_ID))]);
        let nulls = sum(1, mul(vec![table("t", 1), same_row(1), is_null(1)]));
        assert!(proved(&add(vec![rest.clone(), nulls.clone()]), &whole));
        assert!(proved(&whole, &add(vec![rest.clone(), nulls.clone()])));
        assert!(proved(&add(vec![rest.clone(), mul(vec![table("t", OUT_VAR_ID), is_null(OUT_VAR_ID)])]), &whole));
        // The rows whose `b` is NULL beside every row count those twice.
        assert!(!proved(&add(vec![whole.clone(), nulls.clone()]), &whole));
        // And a half that returns the row's `a` in both columns is other rows.
        let other = sum(1, mul(vec![table("t", 1), pred(PredKind::Eq, col(0, OUT_VAR_ID), col(0, 1)), pred(PredKind::Eq, col(1, OUT_VAR_ID), col(0, 1)), is_null(1)]));
        assert!(!proved(&add(vec![rest, other]), &whole));
    }

    #[test]
    fn a_factor_outside_the_sum_is_read_inside_it() {
        // `[out.a = 1]·Σ_x t(x)·[out.a = x.a]` beside `Σ_x t(x)·[out.a = x.a]·¬[x.a = 1]`: the first
        // condition reads no row of its sum, and stands outside it.
        let one = UTerm::Const(UConst::Int(1));
        let is_one = |v: u32| pred(PredKind::Eq, col(0, v), one.clone());
        let hit = mul(vec![is_one(OUT_VAR_ID), bag_over(1, one.clone())]);
        let miss = bag_over(2, not(is_one(2)));
        let whole = bag(one.clone());
        assert!(proved(&add(vec![hit.clone(), miss.clone()]), &whole));
        assert!(proved(&whole, &add(vec![hit.clone(), miss])));
        // With the same condition on both halves the rows whose `a` is not 1 are gone.
        assert!(!proved(&add(vec![hit.clone(), bag_over(2, is_one(2))]), &whole));
        // A factor that holds the sum's own var is not moved into it.
        let captured = mul(vec![is_one(1), bag_over(1, one.clone())]);
        assert!(!proved(&add(vec![captured, bag_over(2, not(is_one(2)))]), &whole));
    }

    #[test]
    fn a_summand_is_not_renamed_onto_a_var_it_binds_itself() {
        // `Σ_0 t(0)·[out = 0.a]·G + Σ_1 t(1)·[out = 1.a]·¬‖Σ_0 t(0)·[0.b = 1.a]‖`, where `G` is
        // `‖Σ_2 t(2)·[2.b = 2.a]‖`: "some row's `b` is its own `a`". The second summand counts the
        // rows whose `a` is no row's `b`. Renamed to var 0 it would read `¬‖Σ_0 t(0)·[0.b = 0.a]‖`,
        // which is `¬G`, and the two summands would be the table. On `{(1, 2), (2, 5)}` they are
        // the one row `(1)`.
        let own = |v: u32| pred(PredKind::Eq, col(0, OUT_VAR_ID), col(0, v));
        let some = |v: u32, a: UTerm| UTerm::Squash(Rc::new(sum(v, mul(vec![table("t", v), pred(PredKind::Eq, col(1, v), a)]))));
        let first = sum(0, mul(vec![table("t", 0), own(0), some(2, col(0, 2))]));
        let second = sum(1, mul(vec![table("t", 1), own(1), not(some(0, col(0, 1)))]));
        let whole = bag(UTerm::Const(UConst::Int(1)));
        assert!(!proved(&add(vec![first.clone(), second.clone()]), &whole));
        assert!(!proved(&whole, &add(vec![first, second])));
        assert!(mentions(&some(0, col(0, 1)), 0) && mentions(&some(0, col(0, 1)), 1) && !mentions(&some(0, col(0, 1)), 2));
    }
}
