// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! Normalization: rewrite one side's closed term toward a canonical sum-of-products form so rung
//! 2's alpha-equivalence ([`crate::solver::alpha`]) can compare the two sides. A port of the sound core of
//! SQLSolver's `UNormalization` + `QueryUExprNormalizer`, not a transcription: rules that are
//! unsound as written there (a POWER inversion, an equality accepted against the wrong term, a
//! squash remainder dropped when splitting summations) are left out, and every rule is a pure
//! function over `Rc`-shared terms instead of an in-place mutation.
//!
//! Two scoping decisions carry the soundness argument:
//! * **Binders are renamed apart** before every round ([`Normalizer::rename_apart`]). `Rc` sharing
//!   and the translator's reuse of a relation's term (e.g. `JOIN`'s null-padding branch) leave the
//!   same `Base` id bound in several places; the summation rules (promote, merge) are only correct
//!   when every binder is unique, which is Java's `renameSameBoundedVarSummation` precondition too.
//! * **Only multiplicity positions are rewritten.** The children of `Add`/`Mul`/`Squash`/`Neg`/`Sum`
//!   reached from the root are multiplicities (non-negative integers); `Pred`/`Func` arguments are
//!   values, where `Add`/`Mul` also encode arithmetic and CASE selection over non-numeric values.
//!   Rules that are identities of the multiplicity semiring are therefore never applied to values.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::time::Instant;

use crate::solver::ic::Ics;
use crate::solver::translate::{is_times, NUMERIC_EQ_KEY, OUT_VAR_ID};
use crate::solver::uterm::{mk_mul, mk_sum, Order, PredKind, UConst, UTerm, UVar};

/// Rounds of (simplify, eliminate bound vars, rename apart) before giving up on a fixpoint. Stopping
/// early is sound -- every intermediate term is equivalent to the input -- it only costs proofs.
const MAX_ROUNDS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NormalizeError {
    /// The term grew past the tree-size budget (sum-of-products distribution is exponential).
    TooLarge,
}

/// The time a normalization may still take, read inside a round as well as between rounds: one
/// round on a term within the size budget can run for minutes.
///
/// A [`Normalizer`] and the scratch ones it builds ([`Normalizer::local_rules`]) share one, so
/// they stop together. Once it is out it stays out. A step that finds it out returns at once with
/// whatever it has, which [`Normalizer::round`] drops: the round's answer is the term its last
/// *finished* step gave.
#[derive(Default)]
struct Clock {
    deadline: Option<Instant>,
    out: Cell<bool>,
    /// Calls of [`Clock::out`] since the time was last read: it is read on one in [`Clock::EVERY`].
    asked: Cell<u32>,
    /// For tests: out after this many more calls, whatever the time.
    #[cfg(test)]
    calls_left: Cell<Option<u64>>,
}

impl Clock {
    /// A step asks once for each node it visits or each turn of its loop, which is far more often
    /// than the time is worth reading.
    const EVERY: u32 = 64;

    fn until(deadline: Instant) -> Self {
        Clock { deadline: Some(deadline), ..Clock::default() }
    }

    /// Whether the time is up, as a step asks from inside its work.
    fn out(&self) -> bool {
        #[cfg(test)]
        if let Some(left) = self.calls_left.get() {
            match left {
                0 => self.out.set(true),
                n => self.calls_left.set(Some(n - 1)),
            }
        }
        if !self.out.get() && self.deadline.is_some() {
            let asked = self.asked.get() + 1;
            if asked == Self::EVERY {
                self.asked.set(0);
                self.read();
            } else {
                self.asked.set(asked);
            }
        }
        self.out.get()
    }

    /// Whether the time is up, read now: what a round asks between its steps, some of which do
    /// not ask themselves.
    fn read(&self) -> bool {
        if !self.out.get() && self.deadline.is_some_and(|d| Instant::now() >= d) {
            self.out.set(true);
        }
        self.out.get()
    }
}

pub struct Normalizer {
    /// Column count of every base var the current term mentions.
    pub widths: HashMap<u32, usize>,
    max_tree: usize,
    /// Integrity constraints to rewrite with; empty for none. An explicit parameter, where Java
    /// selects them through static state (`QueryUExprICRewriter.selectIC`).
    ics: Ics,
    /// Set once a step of a round has produced a term past `max_tree`; the round then stops where
    /// it is, and [`Normalizer::normalize`] answers `TooLarge`.
    too_large: std::cell::Cell<bool>,
    /// The tree size of the whole term while [`Normalizer::eliminate_bound`] rewrites it one sum at
    /// a time: each sum's new body is charged its growth here, so many sums that each grow a little
    /// cannot together outgrow the budget unnoticed.
    size_now: std::cell::Cell<usize>,
    /// Past this, [`Normalizer::normalize`] starts no further round, and stops with the term it
    /// has, which is as equivalent to the input as a fixpoint would be.
    deadline: Option<Instant>,
    /// Past its deadline, a round stops where it is, with the term its last finished step gave
    /// ([`Normalizer::round`]).
    clock: Rc<Clock>,
    /// Whether each round also moves the factors every summand of a squash holds out of it
    /// ([`lift_squashes`]). Off by default: the ladder asks for it only after the normal form
    /// without it has failed (`prove::decide`), since it changes where factors sit and so which
    /// terms the rungs see as alike.
    lift: bool,
    /// Whether a lift has moved a factor that mentions a var ([`Normalizer::lifted_open`]).
    lifted_open: std::cell::Cell<bool>,
    /// Whether a round that outgrows the size budget ends the normalization with the term the
    /// round before it gave ([`Normalizer::keeping_the_last_round`]).
    keep_last_round: bool,
}

impl Normalizer {
    pub fn new(widths: HashMap<u32, usize>, max_tree: usize) -> Self {
        Normalizer {
            widths,
            max_tree,
            ics: Ics::default(),
            too_large: std::cell::Cell::new(false),
            size_now: std::cell::Cell::new(0),
            deadline: None,
            clock: Rc::default(),
            lift: false,
            lifted_open: std::cell::Cell::new(false),
            keep_last_round: false,
        }
    }

    /// Stops rewriting at `deadline`, inside a round as between rounds, keeping the steps done so
    /// far.
    pub fn with_deadline(mut self, deadline: Instant) -> Self {
        self.deadline = Some(deadline);
        self.clock = Rc::new(Clock::until(deadline));
        self
    }

    /// Starts no round at or after `deadline`, which may be sooner than the one a round is cut at
    /// ([`Normalizer::with_deadline`], given first): a round that has begun still runs to that.
    pub fn starting_no_round_after(mut self, deadline: Instant) -> Self {
        self.deadline = Some(self.deadline.map_or(deadline, |d| d.min(deadline)));
        self
    }

    /// A round that outgrows the size budget ends the normalization with the term the round
    /// before it gave, where one has finished, and not with [`NormalizeError::TooLarge`].
    ///
    /// For a normalization that a deadline may stop between two rounds
    /// ([`Normalizer::with_deadline`]). Whether the deadline passes before a round starts or
    /// during it is a matter of how fast the rounds before it ran. Without this, the first gives
    /// the term those rounds left and the second, if that round outgrows the budget, gives
    /// nothing, so the answer depends on the machine. With it both give the same term: that
    /// round is taken not to have started.
    pub fn keeping_the_last_round(mut self) -> Self {
        self.keep_last_round = true;
        self
    }

    /// Also lift out of each squash the 0/1 factors every summand holds ([`lift_squashes`]).
    pub fn with_squash_lift(mut self) -> Self {
        self.lift = true;
        self
    }

    /// Whether a lift has moved a factor that mentions a var: the kind that can pin one, as a
    /// filtered `GROUP BY` key's `[out.k = 1]` does. A lift of closed factors alone (a parameter's
    /// NULL flag) pins nothing.
    pub fn lifted_open(&self) -> bool {
        self.lifted_open.get()
    }

    /// Whether `t`, read as a tree, is past the size budget -- and if so, remembers it. Checked after
    /// every step that can grow a term, not only between rounds: distributing a product over a
    /// sum multiplies sizes within one bottom-up pass, and each later step walks the tree, so a
    /// term that has outgrown the budget must not reach the next step.
    fn over_budget(&self, t: &UTerm) -> bool {
        if !self.too_large.get() && t.tree_size(self.max_tree + 1) > self.max_tree {
            self.too_large.set(true);
        }
        self.too_large.get()
    }

    /// Replacing a sum's body `old` with `new` inside the term [`Normalizer::eliminate_bound`] is
    /// rewriting: charges the difference to the whole term's size, and whether that is now past the
    /// budget.
    fn charge(&self, old: &UTerm, new: &UTerm) -> bool {
        let cap = self.max_tree + 1;
        let now = (self.size_now.get() + new.tree_size(cap)).saturating_sub(old.tree_size(cap));
        self.size_now.set(now);
        if now > self.max_tree {
            self.too_large.set(true);
        }
        self.too_large.get()
    }

    /// Rewrites with these constraints as well. The result is then only equivalent to the input
    /// on databases that satisfy them -- which are the only databases a query runs on.
    pub fn with_ics(mut self, ics: Ics) -> Self {
        self.ics = ics;
        self
    }

    pub fn normalize(&mut self, t: &UTerm) -> Result<UTerm, NormalizeError> {
        let t = if self.ics.keys.is_empty() { t.clone() } else { mark_set_tables(t, &self.ics) };
        if self.over_budget(&t) {
            return Err(NormalizeError::TooLarge);
        }
        let mut cur = self.rename_apart(&t);
        // What a round that outgrows the budget is undone to: the state the round before it left,
        // once one has finished.
        let mut before = None;
        for _ in 0..MAX_ROUNDS {
            if self.clock.read() || self.deadline.is_some_and(|d| Instant::now() >= d) {
                return Ok(cur);
            }
            let next = self.round(&cur);
            // Cut inside the round: `next` is what its last finished step gave, and that is the
            // answer, also where the last round is kept (only a round past the size budget is
            // undone). Its own size is what counts: the step it was cut in may have gone past the
            // budget on a term that was dropped, which the remembered flag cannot tell from this
            // one.
            if self.clock.out.get() {
                if next.tree_size(self.max_tree + 1) > self.max_tree {
                    return Err(NormalizeError::TooLarge);
                }
                return Ok(next);
            }
            if self.over_budget(&next) {
                return match before {
                    Some(state) => {
                        self.back_to(state);
                        Ok(cur)
                    }
                    None => Err(NormalizeError::TooLarge),
                };
            }
            if next == cur {
                return Ok(next);
            }
            cur = next;
            if self.keep_last_round {
                before = Some((self.widths.clone(), self.lifted_open.get()));
            }
        }
        Ok(cur)
    }

    /// Back to the state a round left, for a later round that is taken not to have started
    /// ([`Normalizer::keeping_the_last_round`]): the vars there were then, whether a lift had
    /// moved an open factor by then, and no memory of a term past the budget.
    fn back_to(&mut self, (widths, lifted_open): (HashMap<u32, usize>, bool)) {
        self.widths = widths;
        self.lifted_open.set(lifted_open);
        self.too_large.set(false);
    }

    /// One round: local rules, bound-var elimination, renaming apart. Public so tooling can trace
    /// how a term evolves; [`Normalizer::normalize`] is the entry point. A step whose result is past
    /// the size budget ends the round early, with that result, which is still equivalent to `t`.
    ///
    /// So does the deadline, wherever in a step it passes (`Clock`). The step it passes in
    /// returns at once, and what it returns is dropped: the round answers with the term its last
    /// finished step gave, renamed apart as a whole round's is (`Normalizer::cut_short`). Every
    /// step maps a term to an equivalent one, so that term is equivalent to `t` by the steps that
    /// did finish, and nothing is claimed of a step that was cut.
    pub fn round(&mut self, t: &UTerm) -> UTerm {
        let clock = self.clock.clone();
        // The last term a finished step gave: `t` until one has.
        let mut done = t.clone();
        // `$step` applied to `done`, which it becomes, unless the time ran out before it was done.
        macro_rules! step {
            ($step:expr) => {{
                let next = $step;
                if clock.read() {
                    return self.cut_short(&done);
                }
                done = next;
            }};
        }
        step!(simplify_in(&done, &clock));
        if self.lift {
            let mut open = false;
            step!(simplify_in(&lift_squashes(&done, &mut open), &clock));
            if open {
                self.lifted_open.set(true);
            }
        }
        if self.over_budget(&done) {
            return done;
        }
        if !self.ics.not_null.is_empty() {
            step!(self.remove_not_null(&done));
        }
        if !self.ics.keys.is_empty() {
            step!(self.drop_key_squash(&done));
            step!(self.eliminate_by_outer_key(&done));
        }
        step!(absorb(&done));
        step!(canonicalize_congruence(&done));
        if self.over_budget(&done) {
            return done;
        }
        step!(self.contradict_neg_sum(&done));
        self.size_now.set(done.tree_size(self.max_tree + 1));
        step!(self.eliminate_bound(&done));
        if self.over_budget(&done) {
            return done;
        }
        step!(self.merge_complements(&done, false));
        if self.over_budget(&done) {
            return done;
        }
        self.closed(&done)
    }

    /// The end of a round the deadline cut, with `done`, the term its last finished step gave: as
    /// a whole round leaves a term, if it is within the size budget. Not every step is followed by
    /// the size test, and renaming apart unfolds a term's sharing, which for a term past the
    /// budget is the cost the budget is there to prevent. Such a term is returned as it is, and
    /// [`Normalizer::normalize`] refuses it as too large, as it would have at the next test.
    fn cut_short(&mut self, done: &UTerm) -> UTerm {
        if done.tree_size(self.max_tree + 1) > self.max_tree {
            return done.clone();
        }
        self.closed(done)
    }

    /// `t` as a round leaves a term, whether it ran to its end or the deadline cut it: its binders renamed apart, which the summation rules of the
    /// next round and the rungs' comparison both need, and its set tables marked.
    fn closed(&mut self, t: &UTerm) -> UTerm {
        let next = self.rename_apart(t);
        // Squash spines strip set markers (`‖T(x)‖` inside a squash is `T(x)`), and removing a
        // squash can expose such an atom again; re-marking every round keeps one canonical form.
        if self.ics.keys.is_empty() {
            next
        } else {
            mark_set_tables(&next, &self.ics)
        }
    }

    /// A unique key makes a squash redundant (`applyUniqueAddSquash*`, the direction that removes
    /// one): `‖Σ_V body‖` is `Σ_V body` itself when the sum can only be 0 or 1. That holds when every
    /// factor of the body is 0/1 and every bound var `v` of `V` is pinned: it has a keyed table
    /// factor `T(v)` whose key columns the body's equalities tie to terms that mention only free
    /// vars and vars of `V` pinned before it. Taken in the order they are pinned, each var then has
    /// at most one row once the ones before it are fixed, so at most one assignment of `V`
    /// survives. A chain of joins on keys is pinned so: `shop` by the sale's `shop_id`, and
    /// `district` by that shop's `district_id`.
    fn drop_key_squash(&self, t: &UTerm) -> UTerm {
        if self.clock.out() {
            return t.clone();
        }
        match t {
            UTerm::Squash(c) => {
                let inner = self.drop_key_squash(c);
                if let UTerm::Sum { vars, body } = &inner {
                    if self.sum_is_zero_one(vars, body) {
                        return inner;
                    }
                }
                UTerm::Squash(Rc::new(inner))
            }
            UTerm::Add(ts) => UTerm::Add(ts.iter().map(|c| Rc::new(self.drop_key_squash(c))).collect()),
            UTerm::Mul(ts) => UTerm::Mul(ts.iter().map(|c| Rc::new(self.drop_key_squash(c))).collect()),
            UTerm::Neg(c) => UTerm::Neg(Rc::new(self.drop_key_squash(c))),
            UTerm::Sum { vars, body } => UTerm::Sum { vars: vars.clone(), body: Rc::new(self.drop_key_squash(body)) },
            other => pass_args(other, &mut |x| self.drop_key_squash(x)),
        }
    }

    fn sum_is_zero_one(&self, vars: &[UVar], body: &UTerm) -> bool {
        let factors = factors_of(body);
        // A set table's atom is 0/1 even when a squash spine has stripped its `‖·‖` marker.
        let zero_one = |f: &UTerm| is_zero_one(f) || matches!(f, UTerm::Table { name, .. } if self.ics.is_set(name));
        if !factors.iter().all(zero_one) {
            return false;
        }
        let tables = direct_tables(body);
        let classes = Congruence::from_factors(&factors);
        // The vars not yet known to be pinned. A var is pinned when a key of its table is tied to
        // terms that mention none of them: only free vars, and vars pinned before it. Each round
        // pins the vars whose keys are tied so, until a round pins none; the vars one round pins do
        // not rest on each other, since none of them was pinned when the round began.
        let mut unpinned = base_ids(vars);
        loop {
            let pinned: Vec<u32> = unpinned
                .iter()
                .copied()
                .filter(|&v| {
                    tables.iter().filter(|(_, y)| *y == v).any(|(name, _)| {
                        self.ics.keys.get(name).into_iter().flatten().any(|key| {
                            key.iter().all(|&c| {
                                let col = UTerm::Var(UVar::proj(c, UVar::Base(v)));
                                classes.members_of(&col).iter().any(|m| !mentions_any(m, &unpinned))
                            })
                        })
                    })
                })
                .collect();
            if pinned.is_empty() {
                return unpinned.is_empty();
            }
            for v in pinned {
                unpinned.remove(&v);
            }
        }
    }

    /// [`Normalizer::same_key`] across a scope boundary. In a product holding a direct table atom
    /// `T(x)` of a keyed table, a factor `‖Σ_Y b‖` or `¬Σ_Y b` whose body holds a direct `T(y)`,
    /// `y ∈ Y`, with `y.K` tied to `x.K` for a key `K` of `T` -- by the body's equalities or the
    /// product's -- counts at most one `y` wherever the product is non-zero: there `x` is a row of
    /// `T`, and no other row of `T` agrees with it on `K`, so the only `y` the body can hold is `x`.
    /// The sum is then `Σ_{Y∖y} b[y := x]`. This is how `k IN (SELECT k FROM t WHERE p)` over `t`
    /// itself reads as `p`, and an `EXISTS` over the outer table's own key as its filter.
    fn eliminate_by_outer_key(&self, t: &UTerm) -> UTerm {
        if self.clock.out() {
            return t.clone();
        }
        match t {
            UTerm::Mul(fs) => {
                let factors: Vec<UTerm> = fs.iter().map(|f| self.eliminate_by_outer_key(f)).collect();
                let outer = direct_tables(&UTerm::Mul(factors.iter().cloned().map(Rc::new).collect()));
                let factors = if outer.iter().any(|(name, _)| self.ics.keys.contains_key(name)) {
                    factors.iter().map(|f| self.collapse_by_outer_key(f, &outer, &factors)).collect()
                } else {
                    factors
                };
                UTerm::Mul(factors.into_iter().map(Rc::new).collect())
            }
            UTerm::Add(ts) => UTerm::Add(ts.iter().map(|c| Rc::new(self.eliminate_by_outer_key(c))).collect()),
            UTerm::Squash(c) => UTerm::Squash(Rc::new(self.eliminate_by_outer_key(c))),
            UTerm::Neg(c) => UTerm::Neg(Rc::new(self.eliminate_by_outer_key(c))),
            UTerm::Sum { vars, body } => UTerm::Sum { vars: vars.clone(), body: Rc::new(self.eliminate_by_outer_key(body)) },
            other => pass_args(other, &mut |x| self.eliminate_by_outer_key(x)),
        }
    }

    /// One factor `f` of `product`, whose direct table atoms are `outer`, as
    /// [`Normalizer::eliminate_by_outer_key`] reads it. Under the squash or negation, a sum of sums
    /// (an `IN` list distributed over the subquery) is read one summand at a time: each equals its
    /// collapsed form wherever the product is non-zero.
    fn collapse_by_outer_key(&self, f: &UTerm, outer: &[(String, u32)], product: &[UTerm]) -> UTerm {
        let (inner, rewrap): (&UTerm, fn(UTerm) -> UTerm) = match f {
            UTerm::Squash(c) => (c, |t| UTerm::Squash(Rc::new(t))),
            UTerm::Neg(c) => (c, |t| UTerm::Neg(Rc::new(t))),
            _ => return f.clone(),
        };
        match inner {
            UTerm::Sum { .. } => rewrap(self.collapse_sum(inner, outer, product)),
            UTerm::Add(ts) => rewrap(UTerm::Add(ts.iter().map(|s| Rc::new(self.collapse_sum(s, outer, product))).collect())),
            _ => f.clone(),
        }
    }

    /// The sum `s` with its var `y` replaced by the outer row `x` that `y`'s key ties it to, as
    /// [`Normalizer::eliminate_by_outer_key`] says; `s` unchanged when there is none.
    fn collapse_sum(&self, s: &UTerm, outer: &[(String, u32)], product: &[UTerm]) -> UTerm {
        let UTerm::Sum { vars, body } = s else { return s.clone() };
        let bound = base_ids(vars);
        // Candidates first: a bound var guarded by a keyed table the product also holds a row of.
        let candidates: Vec<(String, u32)> = direct_tables(body)
            .into_iter()
            .filter(|(name, y)| bound.contains(y) && self.ics.keys.contains_key(name) && outer.iter().any(|(n, x)| n == name && !bound.contains(x)))
            .collect();
        if candidates.is_empty() {
            return s.clone();
        }
        // The product's equalities hold wherever the product is non-zero, the only place the
        // rewrite claims anything; none of them mentions a var of `Y`.
        let mut known = factors_of(body);
        known.extend(product.iter().filter(|p| matches!(p, UTerm::Pred { kind: PredKind::Eq, .. })).cloned());
        let classes = Congruence::from_factors(&known);
        let col = |i: u32, v: u32| UTerm::Var(UVar::proj(i, UVar::Base(v)));
        for (name, y) in candidates {
            let keys = &self.ics.keys[&name];
            let tied = |x: u32| keys.iter().any(|k| k.iter().all(|&c| classes.same(&col(c, y), &col(c, x))));
            let Some(&(_, x)) = outer.iter().find(|(n, x)| *n == name && !bound.contains(x) && tied(*x)) else { continue };
            let rest: Vec<UVar> = vars.iter().filter(|v| **v != UVar::Base(y)).cloned().collect();
            return mk_sum(rest, simplify_in(&body.rename_base(y, x), &self.clock));
        }
        s.clone()
    }

    /// `applyNotNullRemoveNotNull`: in a product holding a table factor `T(x)` (directly, or inside a
    /// squash factor), every NOT NULL column of `x` -- and every term the product's equalities tie to
    /// it -- is non-null, so its `[· = Null]` tests are 0 throughout the product. The product is 0
    /// whenever `T(x)` is, and when it is not, `x` is a row of `T`.
    fn remove_not_null(&self, t: &UTerm) -> UTerm {
        if self.clock.out() {
            return t.clone();
        }
        match t {
            UTerm::Mul(fs) => {
                let mut factors: Vec<UTerm> = fs.iter().map(|f| (**f).clone()).collect();
                let mut guaranteed = Vec::new();
                for f in &factors {
                    guaranteed_tables(f, &mut guaranteed);
                }
                let mut nonnull: HashSet<UTerm> = HashSet::new();
                for (name, var) in &guaranteed {
                    for c in self.ics.not_null.get(name).into_iter().flatten() {
                        nonnull.insert(UTerm::Var(UVar::proj(*c, var.clone())));
                    }
                }
                if !nonnull.is_empty() {
                    let classes = Congruence::from_factors(&factors);
                    let seeds: Vec<UTerm> = nonnull.iter().cloned().collect();
                    for s in &seeds {
                        nonnull.extend(classes.members_of(s).into_iter().cloned());
                    }
                    factors = factors.iter().map(|f| replace_null_tests(f, &nonnull)).collect();
                }
                UTerm::Mul(factors.iter().map(|f| Rc::new(self.remove_not_null(f))).collect())
            }
            UTerm::Add(ts) => UTerm::Add(ts.iter().map(|c| Rc::new(self.remove_not_null(c))).collect()),
            UTerm::Squash(c) => UTerm::Squash(Rc::new(self.remove_not_null(c))),
            UTerm::Neg(c) => UTerm::Neg(Rc::new(self.remove_not_null(c))),
            UTerm::Sum { vars, body } => UTerm::Sum { vars: vars.clone(), body: Rc::new(self.remove_not_null(body)) },
            other => pass_args(other, &mut |x| self.remove_not_null(x)),
        }
    }

    /// Gives every `Sum` binder a fresh id, numbered in pre-order from 0 so that an unchanged term
    /// renames to itself (the fixpoint test relies on it). Free vars -- the output var -- keep their
    /// id. The result is a tree: sharing is given up here, which the caller's size budget bounds.
    pub fn rename_apart(&mut self, t: &UTerm) -> UTerm {
        let mut out_widths = HashMap::new();
        if let Some(w) = self.widths.get(&OUT_VAR_ID) {
            out_widths.insert(OUT_VAR_ID, *w);
        }
        let mut next = 0u32;
        let renamed = rename(t, &HashMap::new(), &mut next, &self.widths, &mut out_widths);
        self.widths = out_widths;
        renamed
    }

    /// Removes bound vars whose every column is fixed by the equalities of their own sum's body
    /// (`QueryUExprNormalizer.removeDeterminedBoundedVarByTuple`/`ByConst`), and single columns so
    /// fixed (`removeDeterminedBoundedColumnByConst`). Inner sums first.
    fn eliminate_bound(&mut self, t: &UTerm) -> UTerm {
        if self.too_large.get() || self.clock.out() {
            return t.clone();
        }
        match t {
            UTerm::Const(_) | UTerm::Var(_) | UTerm::Table { .. } => t.clone(),
            UTerm::Pred { .. } | UTerm::Func { .. } => pass_args(t, &mut |x| self.eliminate_bound(x)),
            UTerm::Add(ts) => UTerm::Add(ts.iter().map(|c| Rc::new(self.eliminate_bound(c))).collect()),
            UTerm::Mul(ts) => UTerm::Mul(ts.iter().map(|c| Rc::new(self.eliminate_bound(c))).collect()),
            UTerm::Squash(c) => UTerm::Squash(Rc::new(self.eliminate_bound(c))),
            UTerm::Neg(c) => UTerm::Neg(Rc::new(self.eliminate_bound(c))),
            UTerm::Sum { vars, body } => {
                let body = self.eliminate_bound(body);
                self.eliminate_at(vars.clone(), body)
            }
        }
    }

    fn eliminate_at(&mut self, mut vars: Vec<UVar>, mut body: UTerm) -> UTerm {
        while let Some((pos, narrower, next)) = self.eliminate_one(&vars, &body) {
            match narrower {
                Some(z) => vars[pos] = z,
                None => {
                    vars.remove(pos);
                }
            }
            body = next;
        }
        if vars.is_empty() {
            body
        } else {
            UTerm::Sum { vars, body: Rc::new(body) }
        }
    }

    /// The first bound var of `vars` that can be eliminated, or narrowed to a var of fewer columns
    /// (returned in its place), with the body it leaves behind.
    fn eliminate_one(&mut self, vars: &[UVar], body: &UTerm) -> Option<(usize, Option<UVar>, UTerm)> {
        // Out of time: nothing more is eliminated, and no fresh var is minted for a body that
        // would be dropped.
        if self.clock.out() {
            return None;
        }
        let classes = Congruence::from_factors(&factors_of(body));
        for (pos, x) in vars.iter().enumerate() {
            if self.clock.out() {
                return None;
            }
            let UVar::Base(xid) = *x else { continue };
            let Some(&width) = self.widths.get(&xid) else { continue };
            // By tuple: every column of x equals the same column of one other var y of the same
            // width, so x is y (a tuple is its columns). Table atoms of x become atoms of y.
            if let Some(y) = self.same_tuple(&classes, xid, width) {
                return Some((pos, None, body.rename_base(xid, y)));
            }
            // By key (`applyPrimaryImplyTupleEq`): x and y are both rows of a table with a unique
            // NOT NULL key K and agree on K, so they are the same row.
            if let Some(y) = self.same_key(&classes, body, xid) {
                return Some((pos, None, body.rename_base(xid, y)));
            }
            // By constant: every column of x equals some x-free term, and x is in no table atom (a
            // `Table` needs a var, not a tuple of terms). Exactly one x satisfies the equalities, so
            // the sum collapses to the body at that tuple.
            if !mentions_table_of(body, xid) {
                let cols: Option<Vec<UTerm>> = (0..width as u32)
                    .map(|i| classes.pick_free_of(&UTerm::Var(UVar::proj(i, UVar::Base(xid))), xid))
                    .collect();
                if let Some(b) = cols.and_then(|cols| subst_cols(body, xid, &cols)) {
                    // Folded now, while the copies of each substituted term are still identical:
                    // the defining `[x.i = e]` has become `[e = e]`.
                    let b = simplify_in(&b, &self.clock);
                    return (!self.charge(body, &b)).then_some((pos, None, b));
                }
                // By column: one column x.i equals a term e that does not mention x.i (other
                // columns of x may occur in it). For each choice of the other columns exactly one
                // x.i leaves the body non-zero, so the sum ranges over the other columns only, as a
                // fresh var z one column narrower -- fresh, because a copy of this sum elsewhere
                // keeps x. e is renumbered onto z first; its placeholder for x.i is never read.
                if width > 1 {
                    let col = |i: usize, v: u32| UTerm::Var(UVar::proj(i as u32, UVar::Base(v)));
                    for i in 0..width {
                        let Some(e) = classes.pick_free_of_col(&col(i, xid), xid, i as u32) else { continue };
                        let z = self.fresh_id();
                        let mut cols: Vec<UTerm> =
                            (0..width).map(|j| if j == i { UTerm::Const(UConst::Null) } else { col(j - (j > i) as usize, z) }).collect();
                        let Some(e) = subst_cols(&e, xid, &cols) else { continue };
                        cols[i] = e;
                        if let Some(b) = subst_cols(body, xid, &cols) {
                            let b = simplify_in(&b, &self.clock);
                            if self.charge(body, &b) {
                                return None;
                            }
                            self.widths.insert(z, width - 1);
                            return Some((pos, Some(UVar::Base(z)), b));
                        }
                    }
                }
            }
        }
        None
    }

    /// An id no var of the current term has.
    fn fresh_id(&self) -> u32 {
        self.widths.keys().filter(|&&id| id != OUT_VAR_ID).max().map_or(0, |m| m + 1)
    }

    /// Another var y with a direct `T(y)` factor for the same keyed table as a direct `T(x)`, agreeing
    /// with x on every column of one of T's keys.
    fn same_key(&self, classes: &Congruence, body: &UTerm, xid: u32) -> Option<u32> {
        if self.ics.keys.is_empty() {
            return None;
        }
        let tables = direct_tables(body);
        let (name, _) = tables.iter().find(|(_, v)| *v == xid)?;
        let keys = self.ics.keys.get(name)?;
        let col = |i: u32, v: u32| UTerm::Var(UVar::proj(i, UVar::Base(v)));
        tables
            .iter()
            .filter(|(n, y)| n == name && *y != xid)
            .map(|(_, y)| *y)
            .find(|&y| keys.iter().any(|k| k.iter().all(|&c| classes.same(&col(c, xid), &col(c, y)))))
    }

    fn same_tuple(&self, classes: &Congruence, xid: u32, width: usize) -> Option<u32> {
        let col = |i: usize, v: u32| UTerm::Var(UVar::proj(i as u32, UVar::Base(v)));
        let mut candidates: Vec<u32> = classes
            .members_of(&col(0, xid))
            .into_iter()
            .filter_map(|t| match t {
                UTerm::Var(UVar::Proj { index: 0, base }) => match **base {
                    UVar::Base(y) if y != xid => Some(y),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        candidates.sort_unstable();
        candidates.dedup();
        candidates
            .into_iter()
            .find(|&y| self.widths.get(&y) == Some(&width) && (0..width).all(|i| classes.same(&col(i, xid), &col(i, y))))
    }

    /// `simplifySumToZeroByContradictNegSum`: a product with a factor `¬Σ_Y b` is 0 when its other
    /// factors already hold a witness for the sum -- an assignment σ of `Y` to rows in scope under
    /// which every factor of `b` is one of the other factors, or an equality theirs imply. Wherever
    /// the other factors are non-zero, `b[σ] ≥ 1`, and `b[σ]` is one summand of `Σ_Y b`, so the
    /// negation is 0. `b` must be a count, so that no summand is negative. This is how a `LEFT JOIN`
    /// whose row an inner join has already matched loses its null-padded branch.
    fn contradict_neg_sum(&self, t: &UTerm) -> UTerm {
        if self.clock.out() {
            return t.clone();
        }
        match t {
            UTerm::Mul(fs) => {
                let factors: Vec<UTerm> = fs.iter().map(|f| self.contradict_neg_sum(f)).collect();
                if (0..factors.len()).any(|i| self.witnessed(&factors, i)) {
                    return int(0);
                }
                UTerm::Mul(factors.into_iter().map(Rc::new).collect())
            }
            UTerm::Add(ts) => UTerm::Add(ts.iter().map(|c| Rc::new(self.contradict_neg_sum(c))).collect()),
            UTerm::Squash(c) => UTerm::Squash(Rc::new(self.contradict_neg_sum(c))),
            UTerm::Neg(c) => UTerm::Neg(Rc::new(self.contradict_neg_sum(c))),
            UTerm::Sum { vars, body } => UTerm::Sum { vars: vars.clone(), body: Rc::new(self.contradict_neg_sum(body)) },
            other => pass_args(other, &mut |x| self.contradict_neg_sum(x)),
        }
    }

    /// Whether `factors[i]` is `¬Σ_Y b` and the other factors hold a witness for `Σ_Y b`. Each
    /// var of `Y` may be sent to any row the other factors scan from the same table, of the same
    /// width; σ need not be injective, since any assignment of `Y` is one point of the sum.
    fn witnessed(&self, factors: &[UTerm], i: usize) -> bool {
        let UTerm::Neg(n) = &factors[i] else { return false };
        let UTerm::Sum { vars, body } = &**n else { return false };
        if !is_count(body) {
            return false;
        }
        let others: Vec<UTerm> = factors.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, f)| f.clone()).collect();
        let scanned = direct_tables(&UTerm::Mul(others.iter().cloned().map(Rc::new).collect()));
        let inner = direct_tables(body);
        let mut choices: Vec<(u32, Vec<u32>)> = Vec::new();
        for v in vars {
            let UVar::Base(y) = *v else { return false };
            let Some(width) = self.widths.get(&y) else { return false };
            let mut rows: Vec<u32> = inner
                .iter()
                .filter(|(_, id)| *id == y)
                .flat_map(|(name, _)| scanned.iter().filter(move |(n, _)| n == name).map(|(_, z)| *z))
                .filter(|z| self.widths.get(z) == Some(width))
                .collect();
            rows.sort_unstable();
            rows.dedup();
            if rows.is_empty() {
                return false;
            }
            choices.push((y, rows));
        }
        let assignments = choices.iter().try_fold(1usize, |n, (_, rows)| n.checked_mul(rows.len()));
        if assignments.is_none_or(|n| n > MAX_WITNESSES) {
            return false;
        }
        let held: HashSet<&UTerm> = others.iter().collect();
        let classes = Congruence::from_factors(&others);
        let mut pick = vec![0usize; choices.len()];
        loop {
            if self.clock.out() {
                return false;
            }
            let b = choices.iter().zip(&pick).fold((**body).clone(), |b, ((y, rows), &k)| b.rename_base(*y, rows[k]));
            if factors_of(&b).iter().all(|g| implied_nonzero(g, &held, &classes)) {
                return true;
            }
            // Next assignment, odometer-style; done once every position has wrapped.
            let Some(pos) = (0..pick.len()).find(|&p| pick[p] + 1 < choices[p].1.len()) else { return false };
            pick[pos] += 1;
            pick[..pos].iter_mut().for_each(|k| *k = 0);
        }
    }
}

impl Normalizer {
    /// Complementary summands: `Σ_V X·N + Σ_V X·¬N` is `Σ_V X` when `N` is 0/1, since then
    /// `N + ¬N = 1`. This is how a `LEFT JOIN` that can match at most one row, and whose columns
    /// nothing reads, drops out: its matched and null-padded branches add up to the row alone. The
    /// matched branch is rebuilt from the padded one with this round's own rules and recognised by
    /// alpha-equivalence, rung 2's own test, so a merge is only as trusted as a rung-2 proof.
    ///
    /// `set_ctx`: `t` sits on a squash or negation spine of non-negative terms, where only zero
    /// versus non-zero matters. There `N` need not be 0/1: with `X, N ≥ 0`, `X·N + X·¬N` is non-zero
    /// exactly when `X` is, since `N + ¬N ≥ 1`.
    fn merge_complements(&self, t: &UTerm, set_ctx: bool) -> UTerm {
        if self.clock.out() {
            return t.clone();
        }
        match t {
            UTerm::Add(ts) => {
                let mut parts: Vec<UTerm> = ts.iter().map(|c| self.merge_complements(c, set_ctx)).collect();
                if parts.len() <= MAX_MERGE_SUMMANDS {
                    while let Some((p, q, merged)) = self.complement_pair(&parts, set_ctx) {
                        parts.remove(p.max(q));
                        parts.remove(p.min(q));
                        parts.push(merged);
                    }
                }
                match parts.len() {
                    1 => parts.pop().expect("len 1"),
                    _ => UTerm::Add(parts.into_iter().map(Rc::new).collect()),
                }
            }
            UTerm::Mul(ts) => UTerm::Mul(ts.iter().map(|c| Rc::new(self.merge_complements(c, set_ctx))).collect()),
            UTerm::Squash(c) => UTerm::Squash(Rc::new(self.merge_complements(c, spine_nonneg(c)))),
            UTerm::Neg(c) => UTerm::Neg(Rc::new(self.merge_complements(c, spine_nonneg(c)))),
            UTerm::Sum { vars, body } => {
                UTerm::Sum { vars: vars.clone(), body: Rc::new(self.merge_complements(body, set_ctx)) }
            }
            other => pass_args(other, &mut |x| self.merge_complements(x, false)),
        }
    }

    /// The first `(P, Q, Σ_V X)` with `Q = Σ_V X·¬N` for a 0/1 sum `N` (any sum, in a set context)
    /// and `P` alpha-equivalent to `Σ_V X·N`. `V` may be empty, `Q` then being a bare product.
    fn complement_pair(&self, parts: &[UTerm], set_ctx: bool) -> Option<(usize, usize, UTerm)> {
        // Compared without set-table markers: this round's squash spines have stripped them in some
        // places and not others, and on a set table `‖T(x)‖` is `T(x)`.
        let unmarked: Vec<UTerm> = parts.iter().map(|p| unmark_set_tables(p, &self.ics)).collect();
        let mut shapes: Vec<Option<u64>> = vec![None; parts.len()];
        // Which tables each summand scans directly. The rules that rebuild the matched summand
        // merge and rename table atoms but never add or drop a table, so a summand scanning other
        // tables cannot be the match -- a filter that skips the rebuild, which is the cost here.
        let scans: Vec<Vec<String>> = parts.iter().map(|p| table_names(&factors_of(summand_body(p)))).collect();
        for (qi, q) in parts.iter().enumerate() {
            let (vars, body) = match q {
                UTerm::Sum { vars, body } => (vars.clone(), (**body).clone()),
                other => (Vec::new(), other.clone()),
            };
            let factors = factors_of(&body);
            for (ni, f) in factors.iter().enumerate() {
                if self.clock.out() {
                    return None;
                }
                // Only a negated sum -- the "no row matched" of an outer join. A negated predicate
                // (`X·p + X·¬p`) would be as exact, but a product has many of those (every NULL
                // test) and rebuilding a summand for each costs more than it finds.
                let UTerm::Neg(n) = f else { continue };
                let UTerm::Sum { vars: u, body: y } = &**n else { continue };
                let zero_one = self.sum_is_zero_one(u, y);
                if !(zero_one || (set_ctx && spine_nonneg(n))) {
                    continue;
                }
                let rest: Vec<UTerm> = factors.iter().enumerate().filter(|(j, _)| *j != ni).map(|(_, g)| g.clone()).collect();
                let mut would_scan = rest.clone();
                would_scan.extend(factors_of(summand_body(n)));
                let would_scan = table_names(&would_scan);
                if !scans.iter().enumerate().any(|(pi, s)| pi != qi && *s == would_scan) {
                    continue;
                }
                let (matched, matched_widths) = self.local_rules(&mk_sum(vars.clone(), mk_mul(rest.iter().cloned().chain([(**n).clone()]))));
                // Out of time while rebuilding it: no merge is claimed on a term that was cut.
                if self.clock.out.get() {
                    return None;
                }
                let matched = unmark_set_tables(&matched, &self.ics);
                let want = crate::solver::alpha::shape(&matched);
                let hit = unmarked.iter().enumerate().find(|(pi, p)| {
                    *pi != qi
                        && scans[*pi] == would_scan
                        && *shapes[*pi].get_or_insert_with(|| crate::solver::alpha::shape(p)) == want
                        && crate::solver::alpha::alpha_eq(p, &self.widths, &matched, &matched_widths)
                });
                if let Some((pi, _)) = hit {
                    return Some((pi, qi, mk_sum(vars, mk_mul(rest))));
                }
            }
        }
        None
    }

    /// A round's rules up to bound-var elimination, repeated to a fixpoint (pulling a sum out of a
    /// product leaves its body nested one level until the next pass), so that a term rebuilt from a
    /// normalized one reaches the form its neighbours already have. Every rule preserves meaning.
    /// Runs on a copy of the widths, since elimination may mint vars, and returns them with it.
    fn local_rules(&self, t: &UTerm) -> (UTerm, HashMap<u32, usize>) {
        let mut scratch = Normalizer::new(self.widths.clone(), self.max_tree).with_ics(self.ics.clone());
        // One clock for both: the rebuild is part of the round's step, and stops with it.
        scratch.clock = self.clock.clone();
        let mut cur = t.clone();
        for _ in 0..MAX_LOCAL_PASSES {
            let mut next = simplify_in(&cur, &scratch.clock);
            if scratch.clock.out.get() {
                break;
            }
            if scratch.over_budget(&next) {
                // Too large to be the summand it is compared with; the caller's own budget check
                // decides what happens to the round.
                break;
            }
            if !scratch.ics.not_null.is_empty() {
                next = scratch.remove_not_null(&next);
            }
            if !scratch.ics.keys.is_empty() {
                next = scratch.drop_key_squash(&next);
            }
            let next = scratch.contradict_neg_sum(&canonicalize_congruence(&next));
            scratch.size_now.set(next.tree_size(scratch.max_tree + 1));
            let next = scratch.eliminate_bound(&next);
            if scratch.clock.out.get() || next == cur || scratch.too_large.get() {
                break;
            }
            cur = next;
        }
        (cur, scratch.widths)
    }
}

/// Passes [`Normalizer::local_rules`] makes over a rebuilt term.
const MAX_LOCAL_PASSES: usize = 8;

/// A summand's product: the body of a sum, or the term itself.
fn summand_body(t: &UTerm) -> &UTerm {
    match t {
        UTerm::Sum { body, .. } => body,
        other => other,
    }
}

/// The distinct names of the tables `factors` scan directly (`T(x)` or `‖T(x)‖`), sorted.
fn table_names(factors: &[UTerm]) -> Vec<String> {
    let mut names: Vec<String> = direct_tables(&UTerm::Mul(factors.iter().cloned().map(Rc::new).collect())).into_iter().map(|(n, _)| n).collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// Drops, inside a product's squashed or negated factor, the factors its other factors already
/// imply non-zero ([`implied_nonzero`]): `h·‖h·q‖` is `h·‖q‖` and `h·¬(h·q)` is `h·¬q`. Where `h` is 0
/// both sides are; elsewhere `h ≥ 1`, and `h·q` is non-zero exactly when `q` is. Through a sum it
/// applies to the body's factors that mention none of the sum's vars (`Σ_y h·q` is `h·Σ_y q`).
fn absorb(t: &UTerm) -> UTerm {
    match t {
        UTerm::Mul(fs) => {
            let factors: Vec<UTerm> = fs.iter().map(|f| absorb(f)).collect();
            let wraps_a_product = |f: &UTerm| {
                matches!(f, UTerm::Squash(c) | UTerm::Neg(c) if matches!(**c, UTerm::Mul(_) | UTerm::Sum { .. } | UTerm::Add(_)))
            };
            if !factors.iter().any(wraps_a_product) {
                return UTerm::Mul(factors.into_iter().map(Rc::new).collect());
            }
            // A squashed factor is in `held` itself, which is harmless: no factor strictly inside
            // it is it, or the squash of it.
            let held: HashSet<&UTerm> = factors.iter().collect();
            let classes = Congruence::from_factors(&factors);
            let none = HashSet::new();
            let out: Vec<UTerm> = factors
                .iter()
                .map(|f| match f {
                    UTerm::Squash(c) if wraps_a_product(f) => UTerm::Squash(Rc::new(absorb_inside(c, &held, &classes, &none))),
                    UTerm::Neg(c) if wraps_a_product(f) => UTerm::Neg(Rc::new(absorb_inside(c, &held, &classes, &none))),
                    f => f.clone(),
                })
                .collect();
            UTerm::Mul(out.into_iter().map(Rc::new).collect())
        }
        UTerm::Add(ts) => UTerm::Add(ts.iter().map(|c| Rc::new(absorb(c))).collect()),
        UTerm::Squash(c) => UTerm::Squash(Rc::new(absorb(c))),
        UTerm::Neg(c) => UTerm::Neg(Rc::new(absorb(c))),
        UTerm::Sum { vars, body } => UTerm::Sum { vars: vars.clone(), body: Rc::new(absorb(body)) },
        other => pass_args(other, &mut absorb),
    }
}

/// `t`, the operand of a squash or negation, without the factors `held` (outside it) implies
/// non-zero; `bound` are the vars of the sums crossed on the way in, which such a factor must not
/// mention. A sum of terms is read summand by summand: only whether it is zero matters here, and
/// with `h ≥ 1`, `h·q₁ + h·q₂` is zero exactly when `q₁ + q₂` is.
fn absorb_inside(t: &UTerm, held: &HashSet<&UTerm>, classes: &Congruence, bound: &HashSet<u32>) -> UTerm {
    let implied = |f: &UTerm| !mentions_any(f, bound) && implied_nonzero(f, held, classes);
    match t {
        UTerm::Mul(fs) => mk_mul(fs.iter().filter(|f| !implied(f)).map(|f| (**f).clone())),
        UTerm::Add(ts) => UTerm::Add(ts.iter().map(|s| Rc::new(absorb_inside(s, held, classes, bound))).collect()),
        UTerm::Sum { vars, body } => {
            let mut inner = bound.clone();
            inner.extend(base_ids(vars));
            mk_sum(vars.clone(), absorb_inside(body, held, classes, &inner))
        }
        other => other.clone(),
    }
}

/// Summands of one `Add` beyond which [`Normalizer::merge_complements`] does not look for pairs.
const MAX_MERGE_SUMMANDS: usize = 64;

/// Assignments [`Normalizer::witnessed`] tries for one negated sum before giving up.
const MAX_WITNESSES: usize = 64;

/// Whether a factor `g` of a count is at least 1 wherever the factors `held` are all non-zero: it is
/// one of them (a count that is non-zero is at least 1), a squash of one or the operand of a squashed
/// one (`‖h‖ ≠ 0` iff `h ≠ 0`), an equality `held`'s equalities imply, or a positive constant.
fn implied_nonzero(g: &UTerm, held: &HashSet<&UTerm>, classes: &Congruence) -> bool {
    if held.contains(g) {
        return true;
    }
    match g {
        UTerm::Const(UConst::Int(n)) => *n >= 1,
        UTerm::Pred { kind: PredKind::Eq, args } if args.len() == 2 => classes.same(&args[0], &args[1]),
        UTerm::Squash(h) => held.contains(&**h),
        other => held.contains(&UTerm::Squash(Rc::new(other.clone()))),
    }
}

// -- renaming ------------------------------------------------------------------------------------

fn rename(
    t: &UTerm,
    map: &HashMap<u32, u32>,
    next: &mut u32,
    widths: &HashMap<u32, usize>,
    out_widths: &mut HashMap<u32, usize>,
) -> UTerm {
    let var = |v: &UVar| rename_var(v, map);
    match t {
        UTerm::Const(_) => t.clone(),
        UTerm::Var(v) => UTerm::Var(var(v)),
        UTerm::Table { name, var: v } => UTerm::Table { name: name.clone(), var: var(v) },
        UTerm::Pred { kind, args } => {
            UTerm::Pred { kind: *kind, args: args.iter().map(|a| rename(a, map, next, widths, out_widths)).collect() }
        }
        UTerm::Func { name, args } => {
            UTerm::Func { name: name.clone(), args: args.iter().map(|a| rename(a, map, next, widths, out_widths)).collect() }
        }
        UTerm::Add(ts) => UTerm::Add(ts.iter().map(|c| Rc::new(rename(c, map, next, widths, out_widths))).collect()),
        UTerm::Mul(ts) => UTerm::Mul(ts.iter().map(|c| Rc::new(rename(c, map, next, widths, out_widths))).collect()),
        UTerm::Squash(c) => UTerm::Squash(Rc::new(rename(c, map, next, widths, out_widths))),
        UTerm::Neg(c) => UTerm::Neg(Rc::new(rename(c, map, next, widths, out_widths))),
        UTerm::Sum { vars, body } => {
            let mut inner = map.clone();
            let mut fresh = Vec::with_capacity(vars.len());
            for v in vars {
                if let UVar::Base(old) = v {
                    let new = *next;
                    *next += 1;
                    if let Some(w) = widths.get(old) {
                        out_widths.insert(new, *w);
                    }
                    inner.insert(*old, new);
                    fresh.push(UVar::Base(new));
                }
            }
            UTerm::Sum { vars: fresh, body: Rc::new(rename(body, &inner, next, widths, out_widths)) }
        }
    }
}

fn rename_var(v: &UVar, map: &HashMap<u32, u32>) -> UVar {
    match v {
        UVar::Base(id) => UVar::Base(*map.get(id).unwrap_or(id)),
        UVar::Proj { index, base } => UVar::Proj { index: *index, base: Box::new(rename_var(base, map)) },
    }
}

// -- local simplification ------------------------------------------------------------------------

/// The sort key for children and `Eq` arguments: a structural hash that ignores bound var ids (only
/// the free output var's id counts), like Java's `hashForSort`. It must not see bound ids:
/// [`Normalizer::rename_apart`] numbers binders in traversal order, so an id-sensitive key lets the
/// order and the numbering feed each other and the term oscillates instead of reaching a fixpoint.
/// With stable sorts, children that tie keep their previous order.
fn key(t: &UTerm) -> u64 {
    key_in(t, &Clock::default())
}

/// [`key`] as a step of a round computes it, with the round's clock. The hash is of the term as a
/// tree, so over a term whose subterms are shared it walks each as often as it occurs, which is
/// where one pass can run for minutes on a term within the size budget. So it asks the clock at
/// every node, and out of time it stops walking: what it returns then orders nothing, and the
/// round drops the result of the step ([`Normalizer::round`]).
///
/// A sort takes each element's key once (`sort_by_cached_key`), not once for each comparison. The
/// order is the one `sort_by_key` gives, both being stable sorts on the same keys.
fn key_in(t: &UTerm, clock: &Clock) -> u64 {
    fn var(v: &UVar, h: &mut std::collections::hash_map::DefaultHasher) {
        match v {
            UVar::Base(id) => (*id == OUT_VAR_ID).hash(h),
            UVar::Proj { index, base } => {
                index.hash(h);
                var(base, h);
            }
        }
    }
    fn go(t: &UTerm, h: &mut std::collections::hash_map::DefaultHasher, clock: &Clock) {
        if clock.out() {
            return;
        }
        std::mem::discriminant(t).hash(h);
        match t {
            UTerm::Const(c) => c.hash(h),
            UTerm::Var(v) => var(v, h),
            UTerm::Table { name, var: v } => {
                name.hash(h);
                var(v, h);
            }
            UTerm::Pred { kind, args } => {
                kind.hash(h);
                args.iter().for_each(|a| go(a, h, clock));
            }
            UTerm::Func { name, args } => {
                name.hash(h);
                args.iter().for_each(|a| go(a, h, clock));
            }
            UTerm::Add(ts) | UTerm::Mul(ts) => ts.iter().for_each(|c| go(c, h, clock)),
            UTerm::Squash(c) | UTerm::Neg(c) => go(c, h, clock),
            UTerm::Sum { vars, body } => {
                vars.len().hash(h);
                go(body, h, clock);
            }
        }
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    go(t, &mut h, clock);
    h.finish()
}

/// Drops repeated 0/1 factors (`x·x = x` for those), keeping the first of each.
fn dedup_zero_one(factors: &mut Vec<UTerm>) {
    let mut seen: HashSet<UTerm> = HashSet::new();
    factors.retain(|f| !is_zero_one(f) || seen.insert(f.clone()));
}

/// 0/1-valued by construction: predicates, squashes, negations, the constants 0 and 1, and products
/// of those. Not `Table` (a bag multiplicity), not `Add`, not `Sum`.
pub fn is_zero_one(t: &UTerm) -> bool {
    match t {
        UTerm::Const(UConst::Int(0 | 1)) | UTerm::Pred { .. } | UTerm::Squash(_) | UTerm::Neg(_) => true,
        UTerm::Mul(fs) => fs.iter().all(|f| is_zero_one(f)),
        _ => false,
    }
}

fn int(n: i64) -> UTerm {
    UTerm::Const(UConst::Int(n))
}

/// The number a constant `[key(c)]` under SQL's numeric `=` key compares by.
fn numeric_key_operand(t: &UTerm) -> Option<crate::solver::uterm::Number> {
    match t {
        UTerm::Func { name, args } if name == NUMERIC_EQ_KEY => match args.as_slice() {
            [UTerm::Const(c)] => c.number(),
            _ => None,
        },
        _ => None,
    }
}

/// Folds `Pred`s decidable from their arguments alone. Mirrors [`crate::solver::eval`]'s semantics: `Eq`
/// is identity (`Null` equals `Null`), so it folds only when the two constants are the same value
/// or certainly different ones -- `1` against `1.0` is neither, being equal numbers of different
/// types (see [`UConst::same_value`]). An order comparison holds only between two numbers, and is
/// decided exactly. One between two strings is left alone: its answer depends on the collation,
/// which the IR does not carry, and only `C` orders by bytes. SQL's `=` between two numbers is
/// identity of their numeric-key images, which do fold, by exact value.
fn simplify_pred(kind: PredKind, args: &[UTerm]) -> UTerm {
    let (kind, a, b) = match (kind, args) {
        (PredKind::Gt(o), [a, b]) => (PredKind::Lt(o), b, a),
        (PredKind::Ge(o), [a, b]) => (PredKind::Le(o), b, a),
        (k, [a, b]) => (k, a, b),
        _ => return UTerm::Pred { kind, args: args.to_vec() },
    };
    if let (UTerm::Const(x), UTerm::Const(y)) = (a, b) {
        let folded = match kind {
            PredKind::Eq => x.same_value(y),
            PredKind::Ne => x.same_value(y).map(|same| !same),
            PredKind::Lt(_) | PredKind::Le(_) => match (x.number(), y.number()) {
                (Some(p), Some(q)) => Some(if matches!(kind, PredKind::Lt(_)) { p < q } else { p <= q }),
                _ if matches!((x, y), (UConst::Str(_), UConst::Str(_))) => None,
                // NULL, or a number against a string: never ordered.
                _ => Some(false),
            },
            PredKind::Gt(_) | PredKind::Ge(_) => unreachable!("oriented above"),
        };
        if let Some(holds) = folded {
            return int(holds as i64);
        }
    }
    if let (PredKind::Eq | PredKind::Ne, Some(p), Some(q)) = (kind, numeric_key_operand(a), numeric_key_operand(b)) {
        return int(((p == q) == (kind == PredKind::Eq)) as i64);
    }
    if a == b {
        match kind {
            PredKind::Eq => return int(1),
            PredKind::Ne | PredKind::Lt(_) => return int(0),
            // Every value but `Null` is ordered, and equal to itself: `a <= a` is `a` not being
            // `Null` (`eval` reads `Null <= Null` as false, `Null = Null` as true).
            PredKind::Le(_) if !matches!(a, UTerm::Const(_)) => {
                return UTerm::Neg(Rc::new(UTerm::Pred { kind: PredKind::Eq, args: vec![a.clone(), UTerm::Const(UConst::Null)] }));
            }
            _ => {}
        }
    }
    // Identity is symmetric: orient `Eq`/`Ne` canonically, with a `Null` constant always second.
    let (a, b) = match kind {
        PredKind::Eq | PredKind::Ne => {
            let null_first = matches!(a, UTerm::Const(UConst::Null));
            let null_second = matches!(b, UTerm::Const(UConst::Null));
            if null_first || (!null_second && key(b) < key(a)) {
                (b, a)
            } else {
                (a, b)
            }
        }
        _ => (a, b),
    };
    UTerm::Pred { kind, args: vec![a.clone(), b.clone()] }
}

/// Whether some summand of `ts` is the negation of another.
fn holds_a_term_and_its_negation(ts: &[Rc<UTerm>]) -> bool {
    ts.iter().any(|t| matches!(&**t, UTerm::Neg(q) if ts.iter().any(|o| o == q)))
}

/// Every term reached by `+`, `×` and `Σ` from here is non-negative (no negative constant among
/// them), so `x > 0` does not depend on whether a nested `Squash` is kept.
fn spine_nonneg(t: &UTerm) -> bool {
    match t {
        UTerm::Const(UConst::Int(n)) => *n >= 0,
        UTerm::Const(_) | UTerm::Var(_) | UTerm::Func { .. } => false,
        UTerm::Table { .. } | UTerm::Pred { .. } | UTerm::Squash(_) | UTerm::Neg(_) => true,
        UTerm::Add(ts) | UTerm::Mul(ts) => ts.iter().all(|c| spine_nonneg(c)),
        UTerm::Sum { body, .. } => spine_nonneg(body),
    }
}

/// Under `Squash`/`Neg` only zero versus non-zero matters, so squashes nested along the
/// `+`/`×`/`Σ` spine can be dropped (`eliminateSquash`): with non-negative terms, `f(‖y‖) > 0` iff
/// `f(y) > 0` for any `f` built from those operators.
fn strip_squash(t: UTerm) -> UTerm {
    if !spine_nonneg(&t) {
        return t;
    }
    fn go(t: &UTerm) -> UTerm {
        match t {
            UTerm::Squash(c) => go(c),
            UTerm::Add(ts) => UTerm::Add(ts.iter().map(|c| Rc::new(go(c))).collect()),
            UTerm::Mul(ts) => UTerm::Mul(ts.iter().map(|c| Rc::new(go(c))).collect()),
            UTerm::Sum { vars, body } => UTerm::Sum { vars: vars.clone(), body: Rc::new(go(body)) },
            other => other.clone(),
        }
    }
    go(&t)
}

/// One bottom-up pass of local rules over multiplicity positions.
pub fn simplify(t: &UTerm) -> UTerm {
    simplify_in(t, &Clock::default())
}

/// [`simplify`] as a step of a round takes it: with the round's clock, which it asks at every
/// node. Out of time, it returns the term it was given, at every level, and the round drops what
/// comes back ([`Normalizer::round`]).
fn simplify_in(t: &UTerm, clock: &Clock) -> UTerm {
    if clock.out() {
        return t.clone();
    }
    match t {
        UTerm::Const(_) | UTerm::Var(_) | UTerm::Table { .. } => t.clone(),
        // The numeric `=` key depends on its operand's value alone, so a constant there may be any
        // constant of that value; one canonical spelling lets `a = 1.0` and `a = 1` meet.
        UTerm::Func { name, args } if name == NUMERIC_EQ_KEY => {
            let args = args
                .iter()
                .map(|a| match simplify_value_in(a, clock) {
                    UTerm::Const(c) => UTerm::Const(c.numeric_canonical().unwrap_or(c)),
                    other => other,
                })
                .collect();
            UTerm::Func { name: name.clone(), args }
        }
        // A product that is not of integers is uninterpreted, except that it commutes: its two
        // operands are kept in the normal form's order. Nothing else is assumed of it, a `0` or a
        // `1` operand included (`translate::TIMES`).
        UTerm::Func { name, args } if is_times(name) => {
            let mut args: Vec<UTerm> = args.iter().map(|a| simplify_value_in(a, clock)).collect();
            args.sort_by_cached_key(|a| key_in(a, clock));
            UTerm::Func { name: name.clone(), args }
        }
        UTerm::Func { name, args } => {
            UTerm::Func { name: name.clone(), args: args.iter().map(|a| simplify_value_in(a, clock)).collect() }
        }
        UTerm::Pred { kind, args } => {
            simplify_pred(*kind, &args.iter().map(|a| simplify_value_in(a, clock)).collect::<Vec<_>>())
        }
        UTerm::Squash(c) => match strip_squash(simplify_in(c, clock)) {
            UTerm::Const(UConst::Int(n)) => int((n != 0) as i64),
            // Excluded middle: of `q` and `¬q` one is at least 1, so a sum of non-negative terms
            // that holds both is not zero. It is what `c IS NOT DISTINCT FROM c` comes to on a
            // nullable `c`, `‖[c = NULL] + ¬[c = NULL]‖`.
            UTerm::Add(ts) if ts.iter().all(|t| spine_nonneg(t)) && holds_a_term_and_its_negation(&ts) => int(1),
            c if is_zero_one(&c) => c,
            c => UTerm::Squash(Rc::new(c)),
        },
        UTerm::Neg(c) => match strip_squash(simplify_in(c, clock)) {
            UTerm::Const(UConst::Int(n)) => int((n == 0) as i64),
            // ¬¬x is "x ≠ 0", which is x itself only when x is already 0/1.
            UTerm::Neg(inner) if is_zero_one(&inner) => (*inner).clone(),
            UTerm::Neg(inner) => UTerm::Squash(inner),
            // De Morgan: a sum of non-negative terms is 0 iff every summand is, so ¬(a + b) is
            // ¬a · ¬b. Pushing negation inward turns one opaque factor into several, which is what
            // lets a separately stated condition (`c IS NOT NULL` beside `c = $2`) collapse into it.
            UTerm::Add(ts) if ts.iter().all(|t| spine_nonneg(t)) => {
                simplify_mul(ts.iter().map(|t| UTerm::Neg(t.clone())).collect(), clock)
            }
            c => UTerm::Neg(Rc::new(c)),
        },
        // The parts first, and then the time again: ordering the parts of a wide sum or product,
        // and distributing over them, is the costly half, and not worth doing for a result the
        // round drops.
        UTerm::Add(ts) => {
            let parts: Vec<UTerm> = ts.iter().map(|c| simplify_in(c, clock)).collect();
            if clock.out.get() {
                return t.clone();
            }
            simplify_add(parts.into_iter(), clock)
        }
        UTerm::Mul(ts) => {
            let parts: Vec<UTerm> = ts.iter().map(|c| simplify_in(c, clock)).collect();
            if clock.out.get() {
                return t.clone();
            }
            simplify_mul(parts, clock)
        }
        UTerm::Sum { vars, body } => simplify_sum(vars.clone(), simplify_in(body, clock)),
    }
}

/// `t` with `lift_from_squash` applied to every squash of a sum or of a sum of terms, inner ones
/// first.
/// `open` is set when a lifted factor mentions a var.
pub fn lift_squashes(t: &UTerm, open: &mut bool) -> UTerm {
    match t {
        UTerm::Const(_) | UTerm::Var(_) | UTerm::Table { .. } => t.clone(),
        UTerm::Pred { kind, args } => UTerm::Pred { kind: *kind, args: args.iter().map(|a| lift_squashes(a, open)).collect() },
        UTerm::Func { name, args } => UTerm::Func { name: name.clone(), args: args.iter().map(|a| lift_squashes(a, open)).collect() },
        UTerm::Add(ts) => UTerm::Add(ts.iter().map(|c| Rc::new(lift_squashes(c, open))).collect()),
        UTerm::Mul(ts) => UTerm::Mul(ts.iter().map(|c| Rc::new(lift_squashes(c, open))).collect()),
        UTerm::Neg(c) => UTerm::Neg(Rc::new(lift_squashes(c, open))),
        UTerm::Sum { vars, body } => UTerm::Sum { vars: vars.clone(), body: Rc::new(lift_squashes(body, open)) },
        UTerm::Squash(c) => match lift_squashes(c, open) {
            inner @ (UTerm::Sum { .. } | UTerm::Add(_)) => lift_from_squash(inner, open),
            inner => UTerm::Squash(Rc::new(inner)),
        },
    }
}

/// `‖c‖`, with the 0/1 factors that every summand of `c` holds moved out of the squash:
/// `‖Σ_i f·x_i‖ = f·‖Σ_i x_i‖`, where a summand is a sum `Σ_V b` (and `f` a factor of `b` that
/// mentions no var of `V`) or a product. Exact over the naturals: `f` is constant in each summand's
/// own vars, so it leaves each sum and then the addition, and `‖f·x‖ = f·‖x‖` when `f` is 0 or 1.
///
/// It is what lets a `GROUP BY` key that a filter holds constant be eliminated: the group's
/// presence is `‖Σ_src src·[src.k = out.k]‖`, and once `src.k` is the constant, `[out.k = 1]` is a
/// factor of the group's own product, where it pins the output column and eliminates a var
/// projected away. Reading a squash of several sums the same way as a squash of one keeps the two
/// spellings of one condition, a disjunction split into summands or not, in one normal form. Left
/// alone when a summand would keep no factor.
fn lift_from_squash(c: UTerm, open: &mut bool) -> UTerm {
    let summands: Vec<UTerm> = match &c {
        UTerm::Add(ts) => ts.iter().map(|t| (**t).clone()).collect(),
        other => vec![other.clone()],
    };
    let parts: Vec<(Vec<UVar>, Vec<UTerm>)> = summands
        .iter()
        .map(|s| match s {
            UTerm::Sum { vars, body } => (vars.clone(), factors_of(body)),
            other => (Vec::new(), factors_of(other)),
        })
        .collect();
    let liftable = |(vars, fs): &(Vec<UVar>, Vec<UTerm>)| -> Vec<UTerm> {
        let bound = base_ids(vars);
        fs.iter().filter(|f| is_zero_one(f) && !mentions_any(f, &bound)).cloned().collect()
    };
    let mut common = liftable(&parts[0]);
    for p in &parts[1..] {
        let l = liftable(p);
        common.retain(|f| l.contains(f));
    }
    common.dedup();
    if common.is_empty() || parts.iter().any(|(_, fs)| fs.iter().all(|f| common.contains(f))) {
        return UTerm::Squash(Rc::new(c));
    }
    let rest: Vec<UTerm> = parts
        .into_iter()
        .map(|(vars, fs)| {
            let body = mk_mul(fs.into_iter().filter(|f| !common.contains(f)));
            if vars.is_empty() {
                body
            } else {
                mk_sum(vars, body)
            }
        })
        .collect();
    let inner = match rest.len() {
        1 => rest.into_iter().next().expect("one summand"),
        _ => UTerm::Add(rest.into_iter().map(Rc::new).collect()),
    };
    *open |= common.iter().any(|f| !is_closed(f));
    simplify_mul(common.into_iter().chain([UTerm::Squash(Rc::new(inner))]).collect(), &Clock::default())
}

/// A multiplicity by construction: built only from table atoms, predicates, squashes, negations and
/// non-negative integers with `+`, `×` and `Σ`. Such a term denotes a natural number wherever it
/// sits, so even in a value position (a `COUNT`'s sum, say) every multiplicity rule applies to it.
/// Anything with a value leaf (`Var`, `Func`, a non-integer constant) is not.
fn is_count(t: &UTerm) -> bool {
    match t {
        UTerm::Table { .. } | UTerm::Pred { .. } | UTerm::Squash(_) | UTerm::Neg(_) => true,
        UTerm::Const(UConst::Int(n)) => *n >= 0,
        UTerm::Const(_) | UTerm::Var(_) | UTerm::Func { .. } => false,
        UTerm::Add(ts) | UTerm::Mul(ts) => ts.iter().all(|c| is_count(c)),
        UTerm::Sum { body, .. } => is_count(body),
    }
}

/// Applies a multiplicity-position pass to every maximal count-typed subterm below a value position,
/// rebuilding the value structure around them unchanged.
fn in_values(t: &UTerm, pass: &mut dyn FnMut(&UTerm) -> UTerm) -> UTerm {
    if is_count(t) {
        return pass(t);
    }
    match t {
        UTerm::Add(ts) => UTerm::Add(ts.iter().map(|c| Rc::new(in_values(c, pass))).collect()),
        UTerm::Mul(ts) => UTerm::Mul(ts.iter().map(|c| Rc::new(in_values(c, pass))).collect()),
        UTerm::Sum { vars, body } => UTerm::Sum { vars: vars.clone(), body: Rc::new(in_values(body, pass)) },
        UTerm::Func { name, args } => UTerm::Func { name: name.clone(), args: args.iter().map(|a| in_values(a, pass)).collect() },
        other => other.clone(),
    }
}

/// A `Pred`/`Func` node with a multiplicity-position pass applied inside its arguments.
fn pass_args(t: &UTerm, pass: &mut dyn FnMut(&UTerm) -> UTerm) -> UTerm {
    match t {
        UTerm::Pred { kind, args } => UTerm::Pred { kind: *kind, args: args.iter().map(|a| in_values(a, pass)).collect() },
        UTerm::Func { name, args } => UTerm::Func { name: name.clone(), args: args.iter().map(|a| in_values(a, pass)).collect() },
        other => other.clone(),
    }
}

/// One bottom-up pass over a value position (a `Pred`/`Func` argument). There `Add`/`Mul`/`Sum` may
/// be arithmetic or CASE selection over non-numeric values, so they get only rules that hold under
/// both readings -- flattening, `0` annihilating a product, dropping `1` factors and `0` summands,
/// deduplicating 0/1 factors, ordering -- and never distribution, summation promotion, or constant
/// arithmetic. Count-typed subterms ([`is_count`]) are multiplicities wherever they sit, so they get
/// the full rules.
fn simplify_value_in(t: &UTerm, clock: &Clock) -> UTerm {
    if is_count(t) {
        return simplify_in(t, clock);
    }
    if clock.out() {
        return t.clone();
    }
    match t {
        UTerm::Add(ts) => {
            let mut flat: Vec<UTerm> = Vec::new();
            for c in ts.iter().map(|c| simplify_value_in(c, clock)) {
                match c {
                    UTerm::Add(inner) => flat.extend(inner.iter().map(|x| (**x).clone())),
                    UTerm::Const(UConst::Int(0)) => {}
                    other => flat.push(other),
                }
            }
            flat.sort_by_cached_key(|c| key_in(c, clock));
            match flat.len() {
                0 => int(0),
                1 => flat.pop().expect("len 1"),
                _ => UTerm::Add(flat.into_iter().map(Rc::new).collect()),
            }
        }
        UTerm::Mul(ts) => {
            let mut flat: Vec<UTerm> = Vec::new();
            for c in ts.iter().map(|c| simplify_value_in(c, clock)) {
                match c {
                    UTerm::Mul(inner) => flat.extend(inner.iter().map(|x| (**x).clone())),
                    UTerm::Const(UConst::Int(0)) => return int(0),
                    UTerm::Const(UConst::Int(1)) => {}
                    other => flat.push(other),
                }
            }
            flat.sort_by_cached_key(|c| key_in(c, clock));
            dedup_zero_one(&mut flat);
            match flat.len() {
                0 => int(1),
                1 => flat.pop().expect("len 1"),
                _ => UTerm::Mul(flat.into_iter().map(Rc::new).collect()),
            }
        }
        UTerm::Sum { vars, body } => match simplify_value_in(body, clock) {
            UTerm::Const(UConst::Int(0)) => int(0),
            b => UTerm::Sum { vars: vars.clone(), body: Rc::new(b) },
        },
        other => simplify_in(other, clock),
    }
}

fn simplify_add(parts: impl Iterator<Item = UTerm>, clock: &Clock) -> UTerm {
    let mut flat: Vec<UTerm> = Vec::new();
    let mut constant: i64 = 0;
    for p in parts {
        match p {
            UTerm::Add(inner) => flat.extend(inner.iter().map(|c| (**c).clone())),
            UTerm::Const(UConst::Int(n)) if constant.checked_add(n).is_some() => constant += n,
            other => flat.push(other),
        }
    }
    if constant != 0 {
        flat.push(int(constant));
    }
    flat.sort_by_cached_key(|c| key_in(c, clock));
    match flat.len() {
        0 => int(0),
        1 => flat.pop().expect("len 1"),
        _ => UTerm::Add(flat.into_iter().map(Rc::new).collect()),
    }
}

/// Rewrites each pair of factors `[c <= x]` and `[x <= c]` (as [`simplify_pred`] orients them) into
/// `[x = c]`, where `c` is a constant other than `Null` and the order is one whose `=` is identity
/// ([`Order`] other than `Opaque`). That is antisymmetry, and it is the shape an index span gives
/// `x = c`. Returns whether it rewrote any.
///
/// Exactly: for `x` a number or a string, both sides hold iff `x` is `c`; for `x` `Null`, neither
/// does. A closed term in `c`'s place is left alone, since it may be `Null` itself, where `[x = c]`
/// would hold for a `Null` `x` and the span does not. As an equality, the span then substitutes and
/// eliminates as a written `x = c` does.
fn point_spans(flat: &mut Vec<UTerm>) -> bool {
    let le = |t: &UTerm| match t {
        UTerm::Pred { kind: PredKind::Le(o), args } if *o != Order::Opaque && args.len() == 2 => Some((args[0].clone(), args[1].clone())),
        _ => None,
    };
    let point = |t: &UTerm| matches!(t, UTerm::Const(c) if *c != UConst::Null);
    for i in 0..flat.len() {
        let Some((lo, hi)) = le(&flat[i]) else { continue };
        let (c, x) = if point(&lo) && !point(&hi) { (lo, hi) } else { continue };
        let UTerm::Pred { kind, .. } = &flat[i] else { unreachable!() };
        let upper = UTerm::Pred { kind: *kind, args: vec![x.clone(), c.clone()] };
        if let Some(j) = flat.iter().position(|f| *f == upper) {
            let eq = simplify_pred(PredKind::Eq, &[x, c]);
            let (first, second) = (i.min(j), i.max(j));
            flat.remove(second);
            flat[first] = eq;
            return true;
        }
    }
    false
}

fn simplify_mul(parts: Vec<UTerm>, clock: &Clock) -> UTerm {
    let mut flat: Vec<UTerm> = Vec::new();
    let mut constant: i64 = 1;
    for p in parts {
        match p {
            UTerm::Mul(inner) => flat.extend(inner.iter().map(|c| (**c).clone())),
            UTerm::Const(UConst::Int(0)) => return int(0),
            UTerm::Const(UConst::Int(n)) if constant.checked_mul(n).is_some() => constant *= n,
            other => flat.push(other),
        }
    }
    flat.sort_by_cached_key(|c| key_in(c, clock));
    // Out of time: the product as it stands, which is still the product it was given. The rules
    // below hash and compare whole factors, and their result would be dropped.
    if clock.out.get() {
        if constant != 1 {
            flat.push(int(constant));
        }
        return UTerm::Mul(flat.into_iter().map(Rc::new).collect());
    }
    // A 0/1 factor is idempotent (x·x = x); anything else keeps its multiplicity.
    dedup_zero_one(&mut flat);
    if point_spans(&mut flat) {
        return simplify_mul(flat, clock);
    }
    // Distribute over the first sum among the factors: Π·(a + b) → Π·a + Π·b.
    if let Some(pos) = flat.iter().position(|f| matches!(f, UTerm::Add(_))) {
        let UTerm::Add(summands) = flat.remove(pos) else { unreachable!() };
        if constant != 1 {
            flat.push(int(constant));
        }
        return UTerm::Add(
            summands
                .iter()
                .map(|s| {
                    let mut product = flat.clone();
                    product.push((**s).clone());
                    Rc::new(UTerm::Mul(product.into_iter().map(Rc::new).collect()))
                })
                .collect(),
        );
    }
    // Pull a sum outward: Π·Σ_v f → Σ_v (Π·f), when no other factor mentions v.
    if let Some(pos) = flat.iter().position(|f| matches!(f, UTerm::Sum { .. })) {
        let UTerm::Sum { vars, body } = flat[pos].clone() else { unreachable!() };
        let bound: HashSet<u32> = base_ids(&vars);
        let captured = flat.iter().enumerate().any(|(i, f)| i != pos && mentions_any(f, &bound));
        if !captured {
            flat.remove(pos);
            flat.push((*body).clone());
            if constant != 1 {
                flat.push(int(constant));
            }
            return UTerm::Sum { vars, body: Rc::new(UTerm::Mul(flat.into_iter().map(Rc::new).collect())) };
        }
    }
    if constant != 1 {
        flat.push(int(constant));
    }
    match flat.len() {
        0 => int(1),
        1 => flat.pop().expect("len 1"),
        _ => UTerm::Mul(flat.into_iter().map(Rc::new).collect()),
    }
}

fn simplify_sum(vars: Vec<UVar>, body: UTerm) -> UTerm {
    if vars.is_empty() {
        return body;
    }
    match body {
        UTerm::Const(UConst::Int(0)) => int(0),
        // Σ_v (a + b) = Σ_v a + Σ_v b, keeping every binder on both sides.
        UTerm::Add(ts) => UTerm::Add(ts.iter().map(|t| Rc::new(UTerm::Sum { vars: vars.clone(), body: t.clone() })).collect()),
        // Σ_x Σ_y f = Σ_{x,y} f, when the binders are distinct.
        UTerm::Sum { vars: inner, body } if base_ids(&vars).is_disjoint(&base_ids(&inner)) => {
            let mut all = vars;
            all.extend(inner);
            UTerm::Sum { vars: all, body }
        }
        other => UTerm::Sum { vars, body: Rc::new(other) },
    }
}

// -- variable helpers ----------------------------------------------------------------------------

fn base_ids(vars: &[UVar]) -> HashSet<u32> {
    vars.iter().filter_map(|v| if let UVar::Base(id) = v { Some(*id) } else { None }).collect()
}

fn var_base(v: &UVar) -> u32 {
    match v {
        UVar::Base(id) => *id,
        UVar::Proj { base, .. } => var_base(base),
    }
}

/// Whether `t` mentions any of `ids` (bound or free).
pub fn mentions_any(t: &UTerm, ids: &HashSet<u32>) -> bool {
    match t {
        UTerm::Const(_) => false,
        UTerm::Var(v) | UTerm::Table { var: v, .. } => ids.contains(&var_base(v)),
        UTerm::Pred { args, .. } | UTerm::Func { args, .. } => args.iter().any(|a| mentions_any(a, ids)),
        UTerm::Add(ts) | UTerm::Mul(ts) => ts.iter().any(|c| mentions_any(c, ids)),
        UTerm::Squash(c) | UTerm::Neg(c) => mentions_any(c, ids),
        UTerm::Sum { vars, body } => base_ids(vars).iter().any(|v| ids.contains(v)) || mentions_any(body, ids),
    }
}

fn mentions(t: &UTerm, id: u32) -> bool {
    mentions_any(t, &HashSet::from([id]))
}

/// Whether `t` mentions column `i` of `id`, counting any use of `id` as a whole tuple (a table
/// atom, a binder) as one.
fn mentions_col(t: &UTerm, id: u32, i: u32) -> bool {
    match t {
        UTerm::Const(_) => false,
        UTerm::Var(UVar::Proj { index, base }) if **base == UVar::Base(id) => *index == i,
        UTerm::Var(v) | UTerm::Table { var: v, .. } => var_base(v) == id,
        UTerm::Pred { args, .. } | UTerm::Func { args, .. } => args.iter().any(|a| mentions_col(a, id, i)),
        UTerm::Add(ts) | UTerm::Mul(ts) => ts.iter().any(|c| mentions_col(c, id, i)),
        UTerm::Squash(c) | UTerm::Neg(c) => mentions_col(c, id, i),
        UTerm::Sum { vars, body } => base_ids(vars).contains(&id) || mentions_col(body, id, i),
    }
}

fn mentions_table_of(t: &UTerm, id: u32) -> bool {
    match t {
        UTerm::Table { var, .. } => var_base(var) == id,
        UTerm::Const(_) | UTerm::Var(_) => false,
        UTerm::Pred { args, .. } | UTerm::Func { args, .. } => args.iter().any(|a| mentions_table_of(a, id)),
        UTerm::Add(ts) | UTerm::Mul(ts) => ts.iter().any(|c| mentions_table_of(c, id)),
        UTerm::Squash(c) | UTerm::Neg(c) | UTerm::Sum { body: c, .. } => mentions_table_of(c, id),
    }
}

/// Replaces every `Var(Proj(i, Base(id)))` by `cols[i]`. `None` if `id` also occurs any other way
/// (a whole-tuple use, or a binder), which the substitution could not express.
fn subst_cols(t: &UTerm, id: u32, cols: &[UTerm]) -> Option<UTerm> {
    Some(match t {
        UTerm::Const(_) => t.clone(),
        UTerm::Var(UVar::Proj { index, base }) if **base == UVar::Base(id) => cols.get(*index as usize)?.clone(),
        UTerm::Var(v) | UTerm::Table { var: v, .. } if var_base(v) == id => return None,
        UTerm::Var(_) | UTerm::Table { .. } => t.clone(),
        UTerm::Pred { kind, args } => {
            UTerm::Pred { kind: *kind, args: args.iter().map(|a| subst_cols(a, id, cols)).collect::<Option<_>>()? }
        }
        UTerm::Func { name, args } => {
            UTerm::Func { name: name.clone(), args: args.iter().map(|a| subst_cols(a, id, cols)).collect::<Option<_>>()? }
        }
        UTerm::Add(ts) => UTerm::Add(ts.iter().map(|c| subst_cols(c, id, cols).map(Rc::new)).collect::<Option<_>>()?),
        UTerm::Mul(ts) => UTerm::Mul(ts.iter().map(|c| subst_cols(c, id, cols).map(Rc::new)).collect::<Option<_>>()?),
        UTerm::Squash(c) => UTerm::Squash(Rc::new(subst_cols(c, id, cols)?)),
        UTerm::Neg(c) => UTerm::Neg(Rc::new(subst_cols(c, id, cols)?)),
        UTerm::Sum { vars, body } => {
            if base_ids(vars).contains(&id) {
                return None;
            }
            UTerm::Sum { vars: vars.clone(), body: Rc::new(subst_cols(body, id, cols)?) }
        }
    })
}

/// No var and no table anywhere inside: the same value in every environment (a parameter carrier
/// `QPn(..)` over literals, say).
fn is_closed(t: &UTerm) -> bool {
    match t {
        UTerm::Const(_) => true,
        UTerm::Var(_) | UTerm::Table { .. } | UTerm::Sum { .. } => false,
        UTerm::Pred { args, .. } | UTerm::Func { args, .. } => args.iter().all(is_closed),
        UTerm::Add(ts) | UTerm::Mul(ts) => ts.iter().all(|c| is_closed(c)),
        UTerm::Squash(c) | UTerm::Neg(c) => is_closed(c),
    }
}

/// A column, a constant, or a closed term: what congruence rewriting builds classes over. Only the
/// columns are ever substituted; constants and closed terms serve as representatives, which is how
/// `a = $1 AND a = b` comes to say `b = $1`.
fn is_atom(t: &UTerm) -> bool {
    matches!(t, UTerm::Var(UVar::Proj { .. })) || is_closed(t)
}

/// Representative preference: a constant, then a closed term, then a column of the (free) output
/// var, then any other column; then the id-agnostic key, so alpha-equivalent sides choose alike;
/// last a hash that sees ids, so the choice is deterministic. That last tie-break (two bound columns
/// alike but for their var) is stable across rounds because substitution never moves a binder, so
/// pre-order renaming gives the same vars the same ids again.
fn rep_rank(t: &UTerm) -> (u8, u64, u64) {
    let class = match t {
        UTerm::Const(_) => 0,
        UTerm::Var(v) if var_base(v) == OUT_VAR_ID => 2,
        UTerm::Var(_) => 3,
        _ => 1,
    };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    t.hash(&mut h);
    (class, key(t), h.finish())
}

/// Congruence rewriting inside each product (the substitution half of Java's
/// `transformUnrelatedSummation`, and `propagateConstant` for direct equalities). The direct
/// `[a = b]` factors between atoms partition them into classes; within the product every member is
/// identical to every other wherever the product is non-zero, so each other occurrence of a column
/// member may be replaced by the class's representative. The class's own equalities are kept, in
/// the canonical star form `[member = rep]`, so no binding is lost. A class holding two distinct
/// constants makes the product 0 (`simplifyMultiplication`). One holding two constants that are
/// neither the same value nor certainly different ones (`1` and `1.0`, see
/// [`UConst::same_value`]) is left as it stands: no member is replaced, so neither constant is put
/// where the other was.
fn canonicalize_congruence(t: &UTerm) -> UTerm {
    match t {
        UTerm::Mul(fs) => {
            let factors: Vec<UTerm> = fs.iter().map(|f| (**f).clone()).collect();
            let rewritten = rewrite_product(factors);
            match rewritten {
                None => int(0),
                Some(fs) => UTerm::Mul(fs.iter().map(|f| Rc::new(canonicalize_congruence(f))).collect()),
            }
        }
        UTerm::Add(ts) => UTerm::Add(ts.iter().map(|c| Rc::new(canonicalize_congruence(c))).collect()),
        UTerm::Squash(c) => UTerm::Squash(Rc::new(canonicalize_congruence(c))),
        UTerm::Neg(c) => UTerm::Neg(Rc::new(canonicalize_congruence(c))),
        UTerm::Sum { vars, body } => UTerm::Sum { vars: vars.clone(), body: Rc::new(canonicalize_congruence(body)) },
        other => pass_args(other, &mut canonicalize_congruence),
    }
}

/// Factor propagation: in a product, a 0/1 factor `p` is 1 wherever the product is non-zero, so
/// every other occurrence of `p` inside the product may become 1; likewise a factor `¬q` (with `q`
/// 0/1) makes every other occurrence of `q` 0 (Java's `eliminateNegationTerm`). The factors
/// themselves stay, so nothing is lost, and scoping is safe because binders are unique.
fn propagate_factors(factors: Vec<UTerm>) -> Vec<UTerm> {
    let mut known: HashMap<UTerm, UTerm> = HashMap::new();
    for f in &factors {
        match f {
            UTerm::Neg(q) if is_zero_one(q) => {
                known.insert((**q).clone(), int(0));
            }
            p if matches!(p, UTerm::Pred { .. } | UTerm::Squash(_)) => {
                known.insert(p.clone(), int(1));
            }
            _ => {}
        }
    }
    if known.is_empty() {
        return factors;
    }
    let by_hash: HashMap<u64, Vec<(&UTerm, &UTerm)>> = known.iter().fold(HashMap::new(), |mut m, (k, v)| {
        m.entry(tree_hash(k)).or_default().push((k, v));
        m
    });
    factors
        .iter()
        .map(|f| {
            // Rewrite strictly inside each factor, never the factor itself (nor, for `¬q`, its `q`).
            let skip: &UTerm = match f {
                UTerm::Neg(q) => q,
                other => other,
            };
            let inside = |t: &UTerm| rebuild_children(t, &mut |c| replace_known(c, &by_hash, skip).0);
            match f {
                UTerm::Neg(q) => UTerm::Neg(Rc::new(inside(q))),
                other => inside(other),
            }
        })
        .collect()
}

/// A structural hash computed bottom-up by [`combine_hash`], so a traversal can hash every node for
/// the cost of hashing its children once.
fn tree_hash(t: &UTerm) -> u64 {
    let mut child_hashes = Vec::new();
    for_each_child(t, &mut |c| child_hashes.push(tree_hash(c)));
    combine_hash(t, &child_hashes)
}

fn combine_hash(t: &UTerm, child_hashes: &[u64]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::mem::discriminant(t).hash(&mut h);
    match t {
        UTerm::Const(c) => c.hash(&mut h),
        UTerm::Var(v) => v.hash(&mut h),
        UTerm::Table { name, var } => {
            name.hash(&mut h);
            var.hash(&mut h);
        }
        UTerm::Pred { kind, .. } => kind.hash(&mut h),
        UTerm::Func { name, .. } => name.hash(&mut h),
        UTerm::Sum { vars, .. } => vars.hash(&mut h),
        UTerm::Add(_) | UTerm::Mul(_) | UTerm::Squash(_) | UTerm::Neg(_) => {}
    }
    child_hashes.hash(&mut h);
    h.finish()
}

fn for_each_child(t: &UTerm, f: &mut dyn FnMut(&UTerm)) {
    match t {
        UTerm::Const(_) | UTerm::Var(_) | UTerm::Table { .. } => {}
        UTerm::Pred { args, .. } | UTerm::Func { args, .. } => args.iter().for_each(&mut *f),
        UTerm::Add(ts) | UTerm::Mul(ts) => ts.iter().for_each(|c| f(c)),
        UTerm::Squash(c) | UTerm::Neg(c) | UTerm::Sum { body: c, .. } => f(c),
    }
}

fn rebuild_children(t: &UTerm, f: &mut dyn FnMut(&UTerm) -> UTerm) -> UTerm {
    match t {
        UTerm::Const(_) | UTerm::Var(_) | UTerm::Table { .. } => t.clone(),
        UTerm::Pred { kind, args } => UTerm::Pred { kind: *kind, args: args.iter().map(&mut *f).collect() },
        UTerm::Func { name, args } => UTerm::Func { name: name.clone(), args: args.iter().map(&mut *f).collect() },
        UTerm::Add(ts) => UTerm::Add(ts.iter().map(|c| Rc::new(f(c))).collect()),
        UTerm::Mul(ts) => UTerm::Mul(ts.iter().map(|c| Rc::new(f(c))).collect()),
        UTerm::Squash(c) => UTerm::Squash(Rc::new(f(c))),
        UTerm::Neg(c) => UTerm::Neg(Rc::new(f(c))),
        UTerm::Sum { vars, body } => UTerm::Sum { vars: vars.clone(), body: Rc::new(f(body)) },
    }
}

/// Replaces known factors below `t` (never `skip` itself), returning the rewritten term and the
/// hash of the *original* `t`, computed bottom-up so no node is hashed twice.
fn replace_known(t: &UTerm, by_hash: &HashMap<u64, Vec<(&UTerm, &UTerm)>>, skip: &UTerm) -> (UTerm, u64) {
    let mut child_hashes = Vec::new();
    let rebuilt = rebuild_children(t, &mut |c| {
        let (r, h) = replace_known(c, by_hash, skip);
        child_hashes.push(h);
        r
    });
    let h = combine_hash(t, &child_hashes);
    if let Some(candidates) = by_hash.get(&h) {
        if let Some((_, v)) = candidates.iter().find(|(k, _)| *k == t && t != skip) {
            return ((*v).clone(), h);
        }
    }
    (rebuilt, h)
}

/// `None` when the product's equalities force two distinct constants together.
fn rewrite_product(factors: Vec<UTerm>) -> Option<Vec<UTerm>> {
    let factors = propagate_factors(factors);
    let mut defining: Vec<bool> = vec![false; factors.len()];
    let mut uf = Congruence { ids: HashMap::new(), parent: Vec::new() };
    for (i, f) in factors.iter().enumerate() {
        if let UTerm::Pred { kind: PredKind::Eq, args } = f {
            if let [a, b] = args.as_slice() {
                if is_atom(a) && is_atom(b) {
                    defining[i] = true;
                    let (x, y) = (uf.id(a), uf.id(b));
                    let (rx, ry) = (uf.find(x), uf.find(y));
                    uf.parent[rx] = ry;
                }
            }
        }
    }
    if !defining.contains(&true) {
        return Some(factors);
    }
    // Read the classes out in a fixed order: `HashMap` iteration order is randomized per instance,
    // and letting it choose representatives or the order of the star equalities makes the term
    // change every round without converging.
    let mut by_root: HashMap<usize, Vec<UTerm>> = HashMap::new();
    for (term, &i) in &uf.ids {
        by_root.entry(uf.find(i)).or_default().push(term.clone());
    }
    let mut classes: Vec<(usize, Vec<UTerm>)> = by_root.into_iter().collect();
    for (_, members) in &mut classes {
        members.sort_by_key(rep_rank);
    }
    classes.sort_by_key(|(_, members)| rep_rank(&members[0]));
    let mut subst: HashMap<UTerm, UTerm> = HashMap::new();
    let mut stars: Vec<UTerm> = Vec::new();
    let mut kept_roots: HashSet<usize> = HashSet::new();
    for (root, members) in &classes {
        let consts: Vec<&UConst> = members.iter().filter_map(|m| if let UTerm::Const(c) = m { Some(c) } else { None }).collect();
        // "Certainly different" is the complement of one equivalence (same kind and number, or
        // same string), so it shows between some two neighbours whenever it shows at all.
        if consts.windows(2).any(|w| w[0].same_value(w[1]) == Some(false)) {
            return None;
        }
        if consts.windows(2).any(|w| w[0].same_value(w[1]).is_none()) {
            kept_roots.insert(*root);
            continue;
        }
        let rep = members[0].clone();
        for m in members {
            if *m != rep {
                stars.push(simplify_pred(PredKind::Eq, &[m.clone(), rep.clone()]));
                if matches!(m, UTerm::Var(_)) {
                    subst.insert(m.clone(), rep.clone());
                }
            }
        }
    }
    // A defining equality of a class left alone stays as it was.
    let kept = |f: &UTerm| match f {
        UTerm::Pred { args, .. } => uf.ids.get(&args[0]).is_some_and(|&i| kept_roots.contains(&uf.find(i))),
        _ => false,
    };
    let mut out: Vec<UTerm> = factors
        .iter()
        .zip(&defining)
        .filter(|(f, d)| !**d || kept(f))
        .map(|(f, _)| substitute(f, &subst))
        .collect();
    out.extend(stars);
    Some(out)
}

/// Replaces every occurrence of a column that is a key of `subst` by its value, everywhere below
/// `t`. Only `Var` nodes are looked up: hashing every node would cost each subtree's full size
/// again at every level above it.
fn substitute(t: &UTerm, subst: &HashMap<UTerm, UTerm>) -> UTerm {
    if let UTerm::Var(_) = t {
        if let Some(r) = subst.get(t) {
            return r.clone();
        }
    }
    match t {
        UTerm::Const(_) | UTerm::Var(_) | UTerm::Table { .. } => t.clone(),
        UTerm::Pred { kind, args } => UTerm::Pred { kind: *kind, args: args.iter().map(|a| substitute(a, subst)).collect() },
        UTerm::Func { name, args } => UTerm::Func { name: name.clone(), args: args.iter().map(|a| substitute(a, subst)).collect() },
        UTerm::Add(ts) => UTerm::Add(ts.iter().map(|c| Rc::new(substitute(c, subst))).collect()),
        UTerm::Mul(ts) => UTerm::Mul(ts.iter().map(|c| Rc::new(substitute(c, subst))).collect()),
        UTerm::Squash(c) => UTerm::Squash(Rc::new(substitute(c, subst))),
        UTerm::Neg(c) => UTerm::Neg(Rc::new(substitute(c, subst))),
        UTerm::Sum { vars, body } => UTerm::Sum { vars: vars.clone(), body: Rc::new(substitute(body, subst)) },
    }
}

/// The inverse of [`mark_set_tables`]: every `‖T(x)‖` of a set table back to `T(x)`, the same
/// value on the databases the constraints describe.
fn unmark_set_tables(t: &UTerm, ics: &Ics) -> UTerm {
    if ics.keys.is_empty() {
        return t.clone();
    }
    match t {
        UTerm::Squash(c) if matches!(&**c, UTerm::Table { name, .. } if ics.is_set(name)) => (**c).clone(),
        UTerm::Const(_) | UTerm::Var(_) | UTerm::Table { .. } => t.clone(),
        other => rebuild_children(other, &mut |c| unmark_set_tables(c, ics)),
    }
}

/// Wraps every atom of a table that is a set (see [`Ics::is_set`]) as `‖T(x)‖`. That is the identity
/// on such tables, and it makes the atom structurally 0/1, so duplicate occurrences collapse like
/// any other idempotent factor.
fn mark_set_tables(t: &UTerm, ics: &Ics) -> UTerm {
    match t {
        UTerm::Table { name, .. } if ics.is_set(name) => UTerm::Squash(Rc::new(t.clone())),
        UTerm::Squash(c) if matches!(&**c, UTerm::Table { .. }) => t.clone(),
        UTerm::Const(_) | UTerm::Var(_) | UTerm::Table { .. } => t.clone(),
        UTerm::Pred { kind, args } => UTerm::Pred { kind: *kind, args: args.iter().map(|a| mark_set_tables(a, ics)).collect() },
        UTerm::Func { name, args } => UTerm::Func { name: name.clone(), args: args.iter().map(|a| mark_set_tables(a, ics)).collect() },
        UTerm::Add(ts) => UTerm::Add(ts.iter().map(|c| Rc::new(mark_set_tables(c, ics))).collect()),
        UTerm::Mul(ts) => UTerm::Mul(ts.iter().map(|c| Rc::new(mark_set_tables(c, ics))).collect()),
        UTerm::Squash(c) => UTerm::Squash(Rc::new(mark_set_tables(c, ics))),
        UTerm::Neg(c) => UTerm::Neg(Rc::new(mark_set_tables(c, ics))),
        UTerm::Sum { vars, body } => UTerm::Sum { vars: vars.clone(), body: Rc::new(mark_set_tables(body, ics)) },
    }
}

/// Tables a factor guarantees its var is a row of: a table atom, or one reached through squashes
/// and products (`‖c‖ > 0` means `c > 0`). Not through sums, negations or additions.
fn guaranteed_tables(f: &UTerm, out: &mut Vec<(String, UVar)>) {
    match f {
        UTerm::Table { name, var } => out.push((name.clone(), var.clone())),
        UTerm::Squash(c) => guaranteed_tables(c, out),
        UTerm::Mul(fs) => fs.iter().for_each(|c| guaranteed_tables(c, out)),
        _ => {}
    }
}

/// `(table, base id)` for every direct `T(x)` or `‖T(x)‖` factor of a product.
fn direct_tables(body: &UTerm) -> Vec<(String, u32)> {
    factors_of(body)
        .into_iter()
        .filter_map(|f| match f {
            UTerm::Table { name, var: UVar::Base(id) } => Some((name, id)),
            UTerm::Squash(c) => match &*c {
                UTerm::Table { name, var: UVar::Base(id) } => Some((name.clone(), *id)),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// Replaces every `[t = Null]` whose `t` is known non-null by 0.
fn replace_null_tests(t: &UTerm, nonnull: &HashSet<UTerm>) -> UTerm {
    match t {
        UTerm::Pred { kind: PredKind::Eq, args } if args.len() == 2 => {
            let tested = match (&args[0], &args[1]) {
                (a, UTerm::Const(UConst::Null)) | (UTerm::Const(UConst::Null), a) => Some(a),
                _ => None,
            };
            if tested.is_some_and(|a| nonnull.contains(a)) {
                return int(0);
            }
            UTerm::Pred { kind: PredKind::Eq, args: args.iter().map(|a| replace_null_tests(a, nonnull)).collect() }
        }
        UTerm::Const(_) | UTerm::Var(_) | UTerm::Table { .. } => t.clone(),
        UTerm::Pred { kind, args } => UTerm::Pred { kind: *kind, args: args.iter().map(|a| replace_null_tests(a, nonnull)).collect() },
        UTerm::Func { name, args } => UTerm::Func { name: name.clone(), args: args.iter().map(|a| replace_null_tests(a, nonnull)).collect() },
        UTerm::Add(ts) => UTerm::Add(ts.iter().map(|c| Rc::new(replace_null_tests(c, nonnull))).collect()),
        UTerm::Mul(ts) => UTerm::Mul(ts.iter().map(|c| Rc::new(replace_null_tests(c, nonnull))).collect()),
        UTerm::Squash(c) => UTerm::Squash(Rc::new(replace_null_tests(c, nonnull))),
        UTerm::Neg(c) => UTerm::Neg(Rc::new(replace_null_tests(c, nonnull))),
        UTerm::Sum { vars, body } => UTerm::Sum { vars: vars.clone(), body: Rc::new(replace_null_tests(body, nonnull)) },
    }
}

/// The direct factors of a sum body: the conjuncts every non-zero summand of it satisfies.
fn factors_of(body: &UTerm) -> Vec<UTerm> {
    match body {
        UTerm::Mul(fs) => fs.iter().map(|f| (**f).clone()).collect(),
        other => vec![other.clone()],
    }
}

// -- congruence ----------------------------------------------------------------------------------

/// Equivalence classes of terms under the `[a = b]` factors of one product. Because each such
/// factor is a conjunct, every non-zero term of the product has `a` and `b` identical, so members
/// of a class may replace each other inside it.
struct Congruence {
    ids: HashMap<UTerm, usize>,
    parent: Vec<usize>,
}

impl Congruence {
    fn from_factors(factors: &[UTerm]) -> Self {
        let mut c = Congruence { ids: HashMap::new(), parent: Vec::new() };
        for f in factors {
            if let UTerm::Pred { kind: PredKind::Eq, args } = f {
                if let [a, b] = args.as_slice() {
                    let (x, y) = (c.id(a), c.id(b));
                    let (rx, ry) = (c.find(x), c.find(y));
                    c.parent[rx] = ry;
                }
            }
        }
        c
    }

    fn id(&mut self, t: &UTerm) -> usize {
        if let Some(&i) = self.ids.get(t) {
            return i;
        }
        let i = self.parent.len();
        self.parent.push(i);
        self.ids.insert(t.clone(), i);
        i
    }

    fn find(&self, mut i: usize) -> usize {
        while self.parent[i] != i {
            i = self.parent[i];
        }
        i
    }

    fn same(&self, a: &UTerm, b: &UTerm) -> bool {
        match (self.ids.get(a), self.ids.get(b)) {
            (Some(&x), Some(&y)) => self.find(x) == self.find(y),
            _ => a == b,
        }
    }

    fn members_of(&self, t: &UTerm) -> Vec<&UTerm> {
        let Some(&i) = self.ids.get(t) else { return Vec::new() };
        let root = self.find(i);
        self.ids.iter().filter(|(_, &j)| self.find(j) == root).map(|(m, _)| m).collect()
    }

    /// A member of `t`'s class that does not mention `id`, chosen deterministically (smallest, then
    /// by structural hash) so both runs of an unchanged term pick the same one.
    fn pick_free_of(&self, t: &UTerm, id: u32) -> Option<UTerm> {
        self.members_of(t)
            .into_iter()
            .filter(|m| !mentions(m, id))
            .min_by_key(|m| (m.tree_size(usize::MAX), key(m)))
            .cloned()
    }

    /// A member of `t`'s class that does not mention column `i` of `id`, chosen as
    /// [`Congruence::pick_free_of`] chooses. Other columns of `id` may occur in it.
    fn pick_free_of_col(&self, t: &UTerm, id: u32, i: u32) -> Option<UTerm> {
        self.members_of(t)
            .into_iter()
            .filter(|m| !mentions_col(m, id, i))
            .min_by_key(|m| (m.tree_size(usize::MAX), key(m)))
            .cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn col(i: u32, v: u32) -> UTerm {
        UTerm::Var(UVar::proj(i, UVar::Base(v)))
    }

    fn eq(a: UTerm, b: UTerm) -> UTerm {
        UTerm::Pred { kind: PredKind::Eq, args: vec![a, b] }
    }

    #[test]
    fn a_projection_of_every_column_collapses_to_the_table() {
        // Σ_x T(x)·[out.0 = x.0]·[out.1 = x.1]  →  T(out)
        let term = UTerm::Sum {
            vars: vec![UVar::Base(0)],
            body: Rc::new(UTerm::Mul(vec![
                Rc::new(UTerm::Table { name: "t".into(), var: UVar::Base(0) }),
                Rc::new(eq(col(0, OUT_VAR_ID), col(0, 0))),
                Rc::new(eq(col(1, OUT_VAR_ID), col(1, 0))),
            ])),
        };
        let widths = HashMap::from([(0, 2), (OUT_VAR_ID, 2)]);
        let got = Normalizer::new(widths, 1_000_000).normalize(&term).unwrap();
        assert_eq!(got, UTerm::Table { name: "t".into(), var: UVar::Base(OUT_VAR_ID) });
    }

    #[test]
    fn a_squashed_sum_of_a_term_and_its_negation_is_one() {
        // Excluded middle: `‖q + ¬q‖` is 1, with other non-negative summands beside it or not.
        let q = eq(col(1, 0), UTerm::Const(UConst::Null));
        let r = eq(col(2, 0), col(3, 0));
        let neg = |t: &UTerm| UTerm::Neg(Rc::new(t.clone()));
        let squash = |ts: Vec<UTerm>| UTerm::Squash(Rc::new(UTerm::Add(ts.into_iter().map(Rc::new).collect())));
        assert_eq!(simplify(&squash(vec![q.clone(), neg(&q)])), int(1));
        assert_eq!(simplify(&squash(vec![r.clone(), neg(&q), q.clone()])), int(1));
        // A term beside the negation of another is no such pair.
        assert_ne!(simplify(&squash(vec![q.clone(), neg(&r)])), int(1));
    }

    #[test]
    fn a_partial_projection_keeps_its_sum() {
        // Σ_x T(x)·[out.0 = x.0] with x two columns wide: x.1 is free, so x must stay bound.
        let term = UTerm::Sum {
            vars: vec![UVar::Base(0)],
            body: Rc::new(UTerm::Mul(vec![
                Rc::new(UTerm::Table { name: "t".into(), var: UVar::Base(0) }),
                Rc::new(eq(col(0, OUT_VAR_ID), col(0, 0))),
            ])),
        };
        let widths = HashMap::from([(0, 2), (OUT_VAR_ID, 1)]);
        let got = Normalizer::new(widths, 1_000_000).normalize(&term).unwrap();
        assert!(matches!(got, UTerm::Sum { .. }), "got {got:?}");
    }

    fn mul(fs: Vec<UTerm>) -> UTerm {
        UTerm::Mul(fs.into_iter().map(Rc::new).collect())
    }

    fn sum(vars: &[u32], body: UTerm) -> UTerm {
        UTerm::Sum { vars: vars.iter().map(|v| UVar::Base(*v)).collect(), body: Rc::new(body) }
    }

    fn table(v: u32) -> UTerm {
        UTerm::Table { name: "t".into(), var: UVar::Base(v) }
    }

    fn null() -> UTerm {
        UTerm::Const(UConst::Null)
    }

    #[test]
    fn a_not_null_column_of_a_scanned_row_is_never_null() {
        // Σ_x T(x)·¬[x.0 = Null]·[out.0 = x.0], with t.0 NOT NULL  →  T(out)
        let term = sum(&[0], mul(vec![table(0), UTerm::Neg(Rc::new(eq(col(0, 0), null()))), eq(col(0, OUT_VAR_ID), col(0, 0))]));
        let ics = Ics { not_null: HashMap::from([("t".into(), HashSet::from([0]))]), keys: HashMap::new() };
        let widths = HashMap::from([(0, 1), (OUT_VAR_ID, 1)]);
        let got = Normalizer::new(widths.clone(), 1_000_000).with_ics(ics).normalize(&term).unwrap();
        assert_eq!(got, table(OUT_VAR_ID));
        // Without the constraint the null test has to stay.
        let without = Normalizer::new(widths, 1_000_000).normalize(&term).unwrap();
        assert_ne!(without, table(OUT_VAR_ID));
    }

    #[test]
    fn a_self_join_on_a_key_is_the_table_itself() {
        // Σ_{x,y} T(x)·T(y)·[x.0 = y.0]·[out.0 = x.1]·[out.1 = y.1]   vs   Σ_x T(x)·[out.0 = x.1]·[out.1 = x.1]
        let joined = sum(
            &[0, 1],
            mul(vec![table(0), table(1), eq(col(0, 0), col(0, 1)), eq(col(0, OUT_VAR_ID), col(1, 0)), eq(col(1, OUT_VAR_ID), col(1, 1))]),
        );
        let single = sum(&[0], mul(vec![table(0), eq(col(0, OUT_VAR_ID), col(1, 0)), eq(col(1, OUT_VAR_ID), col(1, 0))]));
        let ics = Ics {
            not_null: HashMap::from([("t".into(), HashSet::from([0]))]),
            keys: HashMap::from([("t".into(), vec![vec![0]])]),
        };
        let norm = |t: &UTerm, widths: HashMap<u32, usize>, ics: Ics| {
            let mut n = Normalizer::new(widths, 1_000_000).with_ics(ics);
            let t = n.normalize(t).unwrap();
            (t, n.widths)
        };
        let (a, wa) = norm(&joined, HashMap::from([(0, 2), (1, 2), (OUT_VAR_ID, 2)]), ics.clone());
        let (b, wb) = norm(&single, HashMap::from([(0, 2), (OUT_VAR_ID, 2)]), ics);
        assert!(crate::solver::alpha::alpha_eq(&a, &wa, &b, &wb), "{a:?}\n  vs\n{b:?}");
    }

    fn scan(name: &str, v: u32) -> UTerm {
        UTerm::Table { name: name.into(), var: UVar::Base(v) }
    }

    fn not(t: UTerm) -> UTerm {
        UTerm::Neg(Rc::new(t))
    }

    /// `t JOIN u ON t.1 = u.0 LEFT JOIN u AS u1 ON u1.0 = t.1`'s null-padded branch, with `extra`
    /// as further conditions on `u1`, and `joined` the table the inner join scans.
    fn padded_branch(joined: &str, extra: Vec<UTerm>) -> UTerm {
        let mut matched = vec![scan("u", 2), eq(col(0, 2), col(1, 0))];
        matched.extend(extra);
        sum(
            &[0, 1],
            mul(vec![scan("t", 0), scan(joined, 1), eq(col(1, 0), col(0, 1)), not(sum(&[2], mul(matched))), eq(col(0, OUT_VAR_ID), col(0, 0))]),
        )
    }

    #[test]
    fn a_left_join_the_inner_join_already_matched_has_no_padding() {
        let widths = HashMap::from([(0, 2), (1, 2), (2, 2), (OUT_VAR_ID, 1)]);
        let got = Normalizer::new(widths, 1_000_000).normalize(&padded_branch("u", vec![])).unwrap();
        assert_eq!(got, int(0));
    }

    #[test]
    fn a_witness_must_satisfy_every_condition_of_the_negated_sum() {
        // The joined row need not have u.1 = 5, so the left join may still pad.
        let widths = HashMap::from([(0, 2), (1, 2), (2, 2), (OUT_VAR_ID, 1)]);
        let extra = vec![eq(col(1, 2), int(5))];
        let got = Normalizer::new(widths, 1_000_000).normalize(&padded_branch("u", extra)).unwrap();
        assert_ne!(got, int(0));
    }

    #[test]
    fn a_witness_must_be_a_row_of_the_same_table_and_width() {
        let widths = HashMap::from([(0, 2), (1, 2), (2, 2), (OUT_VAR_ID, 1)]);
        let got = Normalizer::new(widths, 1_000_000).normalize(&padded_branch("v", vec![])).unwrap();
        assert_ne!(got, int(0));
        let widths = HashMap::from([(0, 2), (1, 3), (2, 2), (OUT_VAR_ID, 1)]);
        let got = Normalizer::new(widths, 1_000_000).normalize(&padded_branch("u", vec![])).unwrap();
        assert_ne!(got, int(0));
    }

    /// `t LEFT JOIN u ON u.0 = t.1`, reading `out.0` from `t.0` and, when `reads_u`, `out.1` from
    /// `u.1` (null on the padded branch): the matched branch plus the null-padded one.
    fn left_join(reads_u: bool) -> UTerm {
        let mut matched = vec![scan("t", 0), scan("u", 1), eq(col(0, 1), col(1, 0)), eq(col(0, OUT_VAR_ID), col(0, 0))];
        let mut padded = vec![scan("t", 2), not(sum(&[3], mul(vec![scan("u", 3), eq(col(0, 3), col(1, 2))]))), eq(col(0, OUT_VAR_ID), col(0, 2))];
        if reads_u {
            matched.push(eq(col(1, OUT_VAR_ID), col(1, 1)));
            padded.push(eq(col(1, OUT_VAR_ID), null()));
        }
        UTerm::Add(vec![Rc::new(sum(&[0, 1], mul(matched))), Rc::new(sum(&[2], mul(padded)))])
    }

    fn u_keyed_on_0() -> Ics {
        Ics {
            not_null: HashMap::from([("u".into(), HashSet::from([0]))]),
            keys: HashMap::from([("u".into(), vec![vec![0]])]),
        }
    }

    #[test]
    fn an_unread_left_join_on_a_key_is_the_left_table_alone() {
        let widths = HashMap::from([(0, 2), (1, 2), (2, 2), (3, 2), (OUT_VAR_ID, 1)]);
        let mut n = Normalizer::new(widths, 1_000_000).with_ics(u_keyed_on_0());
        let got = n.normalize(&left_join(false)).unwrap();
        assert_eq!(n.round(&got), got, "not a fixpoint");
        let alone = sum(&[0], mul(vec![scan("t", 0), eq(col(0, OUT_VAR_ID), col(0, 0))]));
        let mut m = Normalizer::new(HashMap::from([(0, 2), (OUT_VAR_ID, 1)]), 1_000_000).with_ics(u_keyed_on_0());
        let want = m.normalize(&alone).unwrap();
        assert!(crate::solver::alpha::alpha_eq(&got, &n.widths, &want, &m.widths), "{got:?}\n  vs\n{want:?}");
    }

    #[test]
    fn a_left_join_without_a_key_or_whose_columns_are_read_keeps_both_branches() {
        let widths = HashMap::from([(0, 2), (1, 2), (2, 2), (3, 2), (OUT_VAR_ID, 2)]);
        // Without the key, a row of t may match two rows of u.
        let got = Normalizer::new(widths.clone(), 1_000_000).normalize(&left_join(false)).unwrap();
        assert!(matches!(got, UTerm::Add(_)), "got {got:?}");
        // With it, but reading u.1: the branches differ in what they output.
        let got = Normalizer::new(widths, 1_000_000).with_ics(u_keyed_on_0()).normalize(&left_join(true)).unwrap();
        assert!(matches!(got, UTerm::Add(_)), "got {got:?}");
    }

    #[test]
    fn under_a_squash_an_unread_left_join_needs_no_key() {
        // ‖matched + padded‖: only whether a row of t exists matters, however many rows of u match.
        let widths = HashMap::from([(0, 2), (1, 2), (2, 2), (3, 2), (OUT_VAR_ID, 1)]);
        let mut n = Normalizer::new(widths.clone(), 1_000_000);
        let got = n.normalize(&UTerm::Squash(Rc::new(left_join(false)))).unwrap();
        let alone = UTerm::Squash(Rc::new(sum(&[0], mul(vec![scan("t", 0), eq(col(0, OUT_VAR_ID), col(0, 0))]))));
        let mut m = Normalizer::new(HashMap::from([(0, 2), (OUT_VAR_ID, 1)]), 1_000_000);
        let want = m.normalize(&alone).unwrap();
        assert!(crate::solver::alpha::alpha_eq(&got, &n.widths, &want, &m.widths), "{got:?}\n  vs\n{want:?}");
        // Reading u's columns still keeps the branches apart.
        let widths = HashMap::from([(0, 2), (1, 2), (2, 2), (3, 2), (OUT_VAR_ID, 2)]);
        let mut n = Normalizer::new(widths, 1_000_000);
        let got = n.normalize(&UTerm::Squash(Rc::new(left_join(true)))).unwrap();
        assert!(!crate::solver::alpha::alpha_eq(&got, &n.widths, &want, &m.widths), "{got:?}");
    }

    /// `SELECT a FROM (SELECT a, b [, COUNT(*)] FROM t GROUP BY a, b) g`: the group var's key
    /// columns, plus a count column only when `counted`, and the group's existence.
    fn grouped(counted: bool) -> UTerm {
        let group = |v: u32| mul(vec![scan("t", v), eq(col(0, v), col(0, 0)), eq(col(1, v), col(1, 0))]);
        let mut fs = vec![eq(col(0, OUT_VAR_ID), col(0, 0)), UTerm::Squash(Rc::new(sum(&[1], group(1))))];
        if counted {
            fs.push(eq(col(2, 0), sum(&[2], group(2))));
        }
        sum(&[0], mul(fs))
    }

    #[test]
    fn an_unread_aggregate_column_of_a_group_drops_out() {
        let norm = |counted: bool| {
            let width = if counted { 3 } else { 2 };
            let mut n = Normalizer::new(HashMap::from([(0, width), (1, 2), (2, 2), (OUT_VAR_ID, 1)]), 1_000_000);
            let t = n.normalize(&grouped(counted)).unwrap();
            (t, n.widths)
        };
        let ((a, wa), (b, wb)) = (norm(true), norm(false));
        assert!(crate::solver::alpha::alpha_eq(&a, &wa, &b, &wb), "{a:?}\n  vs\n{b:?}");
        // The unfixed key column b still ranges: one column narrower, but a sum.
        let UTerm::Sum { vars, .. } = &b else { panic!("got {b:?}") };
        let [UVar::Base(g)] = vars.as_slice() else { panic!("got {b:?}") };
        assert_eq!(wb.get(g), Some(&1));
    }

    #[test]
    fn double_negation_of_a_non_zero_one_term_becomes_a_squash() {
        let t = UTerm::Table { name: "t".into(), var: UVar::Base(OUT_VAR_ID) };
        let got = simplify(&UTerm::Neg(Rc::new(UTerm::Neg(Rc::new(t.clone())))));
        assert_eq!(got, UTerm::Squash(Rc::new(t)));
    }

    #[test]
    fn decimal_and_integer_constants_compare_numerically_only_under_sql_equality() {
        // `Eq` is identity, and `1.0` and `1` are equal numbers but not one value (`CAST(1.0 AS
        // TEXT)` is not `CAST(1 AS TEXT)`), so their identity is left open. SQL's `1.0 = 1`, the
        // numeric key's equality, is true; and two different numbers are different either way.
        let (one, one_dec) = (int(1), UTerm::Const(UConst::Decimal("1.0".into())));
        let open = UTerm::Pred { kind: PredKind::Eq, args: vec![one_dec.clone(), one.clone()] };
        assert_eq!(simplify_pred(PredKind::Eq, &[one_dec.clone(), one.clone()]), open);
        let key = |c: UTerm| simplify(&UTerm::Func { name: NUMERIC_EQ_KEY.into(), args: vec![c] });
        assert_eq!(simplify_pred(PredKind::Eq, &[key(one_dec.clone()), key(one.clone())]), int(1));
        assert_eq!(simplify_pred(PredKind::Eq, &[UTerm::Const(UConst::Decimal("1.5".into())), one]), int(0));
    }

    /// The size budget is charged inside a round, where a term grows, not only between rounds.
    mod budget_within_a_round {
        use super::*;

        fn atom(name: String) -> UTerm {
            UTerm::Table { name, var: UVar::Base(OUT_VAR_ID) }
        }

        #[test]
        fn a_product_of_sums_that_doubles_per_level_in_one_pass_is_too_large() {
            // `(a39 + b39) · ((a38 + b38) · (… · (a0 + b0)))`: one bottom-up pass distributes every
            // level, each doubling the tree, so the first pass's result is far past the budget
            // though its input is a few hundred nodes. Every later step would walk that tree.
            let mut t = UTerm::Add(vec![Rc::new(atom("a0".into())), Rc::new(atom("b0".into()))]);
            for i in 1..40 {
                let sum = UTerm::Add(vec![Rc::new(atom(format!("a{i}"))), Rc::new(atom(format!("b{i}")))]);
                t = UTerm::Mul(vec![Rc::new(sum), Rc::new(t)]);
            }
            let widths = HashMap::from([(OUT_VAR_ID, 1)]);
            let started = std::time::Instant::now();
            assert_eq!(Normalizer::new(widths, 1_000_000).normalize(&t), Err(NormalizeError::TooLarge));
            assert!(started.elapsed() < std::time::Duration::from_secs(30), "took {:?}", started.elapsed());
        }

        /// `count` products of `each` distinct table atoms, summed.
        fn sum_of_products(count: usize, each: usize) -> UTerm {
            let product = |k: usize| UTerm::Mul((0..each).map(|j| Rc::new(atom(format!("s{k}_{j}")))).collect());
            UTerm::Add((0..count).map(|k| Rc::new(product(k))).collect())
        }

        #[test]
        fn a_term_within_the_budget_is_still_normalized() {
            // Ten thousand nodes: the checks inside the round charge growth, not size.
            let t = sum_of_products(200, 50);
            let widths = HashMap::from([(OUT_VAR_ID, 1)]);
            assert!(Normalizer::new(widths, 1_000_000).normalize(&t).is_ok());
        }

        /// A term whose first round leaves 37 nodes and whose second leaves 117:
        /// `Σx t(x)·¬(Σy u(y)·‖[y.0 = 1] + [y.0 = 2] + [y.0 = 3]‖·¬(Σz t(z)·‖[z.0 = 1] + …‖·[z.1 = y.1]))·[out.0 = x.0]`.
        fn grows_in_its_second_round() -> (UTerm, HashMap<u32, usize>) {
            let in_list = |c: UTerm| UTerm::Squash(Rc::new(UTerm::Add((1..=3).map(|k| Rc::new(eq(c.clone(), int(k)))).collect())));
            let inner = sum(&[2], mul(vec![scan("t", 2), in_list(col(0, 2)), eq(col(1, 2), col(1, 1))]));
            let outer = sum(&[1], mul(vec![scan("u", 1), in_list(col(0, 1)), not(inner)]));
            let t = sum(&[0], mul(vec![scan("t", 0), not(outer), eq(col(0, OUT_VAR_ID), col(0, 0))]));
            (t, HashMap::from([(0, 2), (1, 2), (2, 2), (OUT_VAR_ID, 1)]))
        }

        #[test]
        fn a_round_that_outgrows_the_budget_is_taken_not_to_have_started_where_the_last_round_is_kept() {
            // A normalization a deadline may stop between two rounds must give one term whichever
            // side of the round's start the deadline falls on. Here the budget holds the first
            // round's term and not the second's.
            let (t, widths) = grows_in_its_second_round();
            let budget = 100;
            // The first round, as `normalize` runs it: what a deadline before the second leaves.
            let mut one = Normalizer::new(widths.clone(), budget);
            let start = one.rename_apart(&t);
            let first = one.round(&start);
            assert_ne!(first, start);
            assert!(!one.over_budget(&first), "the first round is within the budget");
            let second = one.round(&first);
            assert!(second.tree_size(usize::MAX) > budget, "the second round is not: {}", second.tree_size(usize::MAX));
            let mut stopped = Normalizer::new(widths.clone(), budget);
            let before_the_second = stopped.round(&start);
            // Left to start the second round, the normalization has nothing to give.
            assert_eq!(Normalizer::new(widths.clone(), budget).normalize(&t), Err(NormalizeError::TooLarge));
            // Keeping the last round, it gives the first round's term, with the vars it had then.
            let mut kept = Normalizer::new(widths.clone(), budget).keeping_the_last_round();
            assert_eq!(kept.normalize(&t), Ok(before_the_second));
            assert_eq!(kept.widths, stopped.widths);
            // And a term that fits is normalized as it is without the option.
            let plain = Normalizer::new(widths.clone(), 1_000_000).normalize(&t);
            assert!(plain.is_ok());
            assert_eq!(Normalizer::new(widths, 1_000_000).keeping_the_last_round().normalize(&t), plain);
        }

        #[test]
        fn a_first_round_that_outgrows_the_budget_has_no_round_to_fall_back_to() {
            // `(s0 + … + s9)·x0·x1·x2·x3`: the first pass distributes the product over the sum, into
            // ten products of five atoms, from an input of 16 nodes.
            let sum = UTerm::Add((0..10).map(|i| Rc::new(atom(format!("s{i}")))).collect());
            let t = UTerm::Mul([sum].into_iter().chain((0..4).map(|i| atom(format!("x{i}")))).map(Rc::new).collect());
            let widths = HashMap::from([(OUT_VAR_ID, 1)]);
            let budget = 40;
            assert!(t.tree_size(usize::MAX) <= budget);
            let mut one = Normalizer::new(widths.clone(), budget);
            let start = one.rename_apart(&t);
            let first = one.round(&start);
            assert!(one.over_budget(&first), "the first round is past the budget");
            let mut n = Normalizer::new(widths, budget).keeping_the_last_round();
            assert_eq!(n.normalize(&t), Err(NormalizeError::TooLarge));
        }
    }

    /// The deadline is read inside a round, where the time goes, not only between rounds (#326).
    mod deadline_within_a_round {
        use super::*;
        use crate::solver::eval::{Db, Env};

        fn widths() -> HashMap<u32, usize> {
            HashMap::from([(0, 2), (1, 2), (2, 2), (3, 2), (OUT_VAR_ID, 1)])
        }

        /// A normalizer for `left_join` whose clock runs out the `calls`-th time a step asks it.
        fn cut_after(calls: u64) -> Normalizer {
            let mut n = Normalizer::new(widths(), 1_000_000).with_ics(u_keyed_on_0());
            n.clock = Rc::new(Clock { calls_left: Cell::new(Some(calls)), ..Clock::default() });
            n
        }

        /// Every binder of `t`, in the order met.
        fn binders(t: &UTerm, out: &mut Vec<u32>) {
            if let UTerm::Sum { vars, .. } = t {
                out.extend(vars.iter().map(var_base));
            }
            for_each_child(t, &mut |c| binders(c, out));
        }

        /// `a` and `b` count the same rows for every output row, on small databases in which `u`
        /// has its key: what "equivalent to the input" means for a normalized term.
        fn assert_same_counts(a: &UTerm, wa: &HashMap<u32, usize>, b: &UTerm, wb: &HashMap<u32, usize>, why: &str) {
            type Rows = Vec<Vec<UConst>>;
            let c = UConst::Int;
            let universe = vec![c(0), c(1), UConst::Null];
            // The rows of `t` and of `u`.
            let dbs: [(Rows, Rows); 3] = [
                (vec![vec![c(0), c(0)], vec![c(0), c(1)], vec![c(1), c(1)]], vec![vec![c(1), c(0)]]),
                (vec![vec![c(1), c(0)], vec![c(1), c(0)]], vec![vec![c(0), c(1)], vec![c(1), c(1)]]),
                (vec![vec![c(0), UConst::Null]], vec![]),
            ];
            for (t, u) in dbs {
                let tables: HashMap<String, Vec<Vec<UConst>>> = [("t".into(), t), ("u".into(), u)].into();
                for out in &universe {
                    let count = |term: &UTerm, w: &HashMap<u32, usize>| {
                        let db = Db::new(tables.clone(), universe.clone(), w.clone());
                        db.count(term, &mut Env::from([(OUT_VAR_ID, vec![out.clone()])])).unwrap()
                    };
                    assert_eq!(count(a, wa), count(b, wb), "{why}: out = {out:?} on {tables:?}\n{a:?}\n  vs\n{b:?}");
                }
            }
        }

        #[test]
        fn a_deadline_already_past_gives_the_input_renamed() {
            let t = left_join(false);
            let mut n = Normalizer::new(widths(), 1_000_000).with_ics(u_keyed_on_0()).with_deadline(Instant::now());
            let got = n.normalize(&t).unwrap();
            let mut m = Normalizer::new(widths(), 1_000_000).with_ics(u_keyed_on_0());
            let want = m.rename_apart(&mark_set_tables(&t, &u_keyed_on_0()));
            assert_eq!(got, want);
        }

        #[test]
        fn a_round_cut_anywhere_answers_with_the_term_a_finished_step_gave() {
            let t = left_join(false);
            let mut uncut = cut_after(u64::MAX);
            let whole = uncut.normalize(&t).unwrap();
            assert_same_counts(&t, &widths(), &whole, &uncut.widths, "uncut");
            let mut cuts = 0;
            for calls in 0.. {
                let mut n = cut_after(calls);
                let got = n.normalize(&t).expect("a cut is not an error");
                if !n.clock.out.get() {
                    // Never asked that often: the whole normalization.
                    assert_eq!(got, whole, "after {calls} calls");
                    break;
                }
                cuts += 1;
                // As a round leaves a term: every binder its own, and of a known width.
                let mut bound = Vec::new();
                binders(&got, &mut bound);
                let distinct: HashSet<u32> = bound.iter().copied().collect();
                assert_eq!(distinct.len(), bound.len(), "a binder twice, cut after {calls} calls: {got:?}");
                assert!(bound.iter().all(|v| n.widths.contains_key(v)), "a binder of no width, cut after {calls} calls");
                // And equivalent to the input, whichever step the cut fell in.
                assert_same_counts(&t, &widths(), &got, &n.widths, &format!("cut after {calls} calls"));
            }
            assert!(cuts > 50, "only {cuts} cuts: the steps do not ask the clock");
        }

        #[test]
        fn a_cut_whose_kept_term_outgrew_the_budget_is_not_renamed_apart() {
            // `(a23 + b23) · (… · (a0 + b0))`: one pass distributes every level, each doubling the
            // tree, so its result is far past the budget as a tree while it shares nearly all of
            // itself. Where the deadline falls in the next step, that result is the term kept.
            // Renaming it apart would unfold every shared copy.
            let atom = |name: String| UTerm::Table { name, var: UVar::Base(OUT_VAR_ID) };
            let mut t = UTerm::Add(vec![Rc::new(atom("a0".into())), Rc::new(atom("b0".into()))]);
            for i in 1..24 {
                let sum = UTerm::Add(vec![Rc::new(atom(format!("a{i}"))), Rc::new(atom(format!("b{i}")))]);
                t = UTerm::Mul(vec![Rc::new(sum), Rc::new(t)]);
            }
            let kept = simplify(&t);
            let budget = 100_000;
            assert!(kept.tree_size(budget + 1) > budget, "the term is too small to test this");
            let mut n = Normalizer::new(HashMap::from([(OUT_VAR_ID, 1)]), budget);
            let started = Instant::now();
            let got = n.cut_short(&kept);
            assert!(got.tree_size(budget + 1) > budget, "returned as it is, for `normalize` to refuse");
            assert!(started.elapsed() < std::time::Duration::from_secs(5), "took {:?}", started.elapsed());
        }

        #[test]
        fn the_rebuild_of_a_summand_stops_with_the_round() {
            // `local_rules` runs a round's rules on a scratch normalizer, which has the same clock.
            let n = cut_after(0);
            let t = left_join(false);
            let (got, _) = n.local_rules(&t);
            assert_eq!(got, t, "no pass finished, so the term is as given");
            assert!(n.clock.out.get());
        }

        #[test]
        fn a_round_that_would_run_long_is_cut_at_the_deadline() {
            // A sum of products of sums: each round distributes one level over every summand, and
            // the term stays within the size budget for longer than the deadline allows.
            let atom = |name: String| UTerm::Table { name, var: UVar::Base(OUT_VAR_ID) };
            let pair = |k: usize, j: usize| UTerm::Add(vec![Rc::new(atom(format!("a{k}_{j}"))), Rc::new(atom(format!("b{k}_{j}")))]);
            let product = |k: usize| UTerm::Mul((0..12).map(|j| Rc::new(pair(k, j))).collect());
            let t = UTerm::Add((0..40).map(|k| Rc::new(product(k))).collect());
            let started = Instant::now();
            let budget = std::time::Duration::from_millis(100);
            let mut n = Normalizer::new(HashMap::from([(OUT_VAR_ID, 1)]), 10_000_000).with_deadline(started + budget);
            let got = n.normalize(&t);
            let took = started.elapsed();
            assert!(n.clock.out.get(), "normalized whole in {took:?}: the term is too small to test the cut");
            assert!(got.is_ok(), "a cut is not an error: {got:?}");
            assert!(took < std::time::Duration::from_secs(5), "took {took:?} past a deadline of {budget:?}");
        }
    }
}
