// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! Rung 3: the set solver (SQLSolver's `SetSolver.java`).
//!
//! Where rung 2 compares two normalized terms syntactically, this rung asks Z3 whether they can
//! differ, for terms whose every summation sits under a squash or negation: there the U-expression
//! is plain first-order logic -- a sum is `∨`, a product `∧`, `Σ` is `∃` -- so the question is
//! decidable enough to hand to a solver. `¬(A = B)` UNSAT means the two agree everywhere.
//!
//! Unlike Java, applicability is not "translation happened not to throw": Java refuses every term
//! with a parameter carrier, a column inside a function, or an `IS NULL`, which rules out most real
//! queries. The encoding (one uninterpreted sort for values, tables as functions to multiplicities,
//! sums as `∃`) is [`crate::solver::smt`]'s, read without its opt-in extensions.

use std::collections::HashMap;

use z3::ast::Bool;
use z3::{Params, PrepareSynchronized, SatResult, Solver};

use crate::solver::smt::{Encoder, Side};
use crate::solver::uterm::{UConst, UTerm, UVar};

/// Z3's own per-query limit. Running out is "not proved", which is sound.
pub const TIMEOUT_MS: u32 = 3_000;

/// A solver that gives up a check after `timeout_ms` and draws from a fixed seed, as [`check`]
/// asks it; `None` if Z3 refuses either setting, which the binding reports and leaves the solver
/// without. A check with no limit is one nothing here bounds, so none is made and no proof is
/// reported.
///
/// Terms live in the calling thread's Z3 context, which the binding creates implicitly, so the time
/// limit and seed are set on the solver rather than on a context.
pub fn solver(timeout_ms: u32) -> Option<Solver> {
    let solver = Solver::new();
    let mut params = Params::new();
    params.set_u32("timeout", timeout_ms);
    params.set_u32("random_seed", 9876);
    solver.set_params(&params).ok()?;
    Some(solver)
}

/// The stack a check's thread runs on. Z3 recurses over a claim as the encoder recursed over the
/// term it came from, so a check gets what a row's own thread has. It is address space, reserved,
/// not memory used.
const CHECK_STACK: usize = 512 << 20;

/// What Z3 says of `claims` taken together, within `timeout_ms` and from the fixed seed: the one
/// place the rungs ask it. `Unknown` also from a Z3 that refuses the time limit or the seed, which
/// the callers read as "not proved".
///
/// The check runs in a Z3 context of its own, never the one `claims` were built in. A check
/// changes its context: the terms it made and released leave their numbers to the terms made next,
/// and Z3's search follows those numbers. A check that its time limit cuts stops wherever the
/// clock finds it, so a later check in the same context searched in a way that differed from run
/// to run, and one claim was proved in under a second on one run and was still open at its limit
/// on the next (#599). So Z3 copies the claims into a new context, which the binding ties to a
/// new thread, and only the answer comes back: what a check does is decided by its claims alone.
pub fn check(claims: &[Bool], timeout_ms: u32) -> SatResult {
    let ask = move |claims: Vec<Bool>| {
        let Some(solver) = solver(timeout_ms) else { return SatResult::Unknown };
        for claim in &claims {
            solver.assert(claim);
        }
        solver.check()
    };
    apart(claims, ask)
}

/// What `ask` makes of a copy of `claims` in a new Z3 context, on a new thread, both gone when it
/// returns. A panic in `ask` is the caller's, and so is having no thread to run it on: a check
/// that was never made is not a claim left unproved, it is the row's error, as a row that cannot
/// start its own thread is.
fn apart<R: Send>(claims: &[Bool], ask: impl FnOnce(Vec<Bool>) -> R + Send) -> R {
    // The copy sits in a context of the handle's own until the thread takes it into its own.
    let moved = claims.synchronized();
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new().stack_size(CHECK_STACK);
        let asked = thread.spawn_scoped(scope, move || ask(moved.recover()));
        let asked = asked.unwrap_or_else(|e| panic!("cannot start the check's thread: {e}"));
        asked.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

/// Whether rung 3 applies: every `Sum` in a multiplicity position sits under a `Squash`/`Neg`, and
/// no `Sum` sits in a value position (an aggregate or scalar-subquery value).
pub fn applicable(t: &UTerm) -> bool {
    fn count(t: &UTerm, under_set: bool) -> bool {
        match t {
            UTerm::Const(UConst::Int(_)) | UTerm::Table { .. } => true,
            UTerm::Const(_) | UTerm::Var(_) | UTerm::Func { .. } => false,
            UTerm::Pred { args, .. } => args.iter().all(value),
            UTerm::Add(ts) | UTerm::Mul(ts) => ts.iter().all(|c| count(c, under_set)),
            UTerm::Squash(c) | UTerm::Neg(c) => count(c, true),
            UTerm::Sum { body, .. } => under_set && count(body, true),
        }
    }
    fn value(t: &UTerm) -> bool {
        match t {
            UTerm::Const(_) | UTerm::Var(UVar::Proj { .. }) | UTerm::Table { .. } => true,
            UTerm::Var(UVar::Base(_)) | UTerm::Sum { .. } => false,
            UTerm::Pred { args, .. } | UTerm::Func { args, .. } => args.iter().all(value),
            UTerm::Add(ts) | UTerm::Mul(ts) => ts.iter().all(|c| value(c)),
            UTerm::Squash(c) | UTerm::Neg(c) => count(c, true),
        }
    }
    count(t, false)
}

/// `Some(true)` when Z3 shows the two terms equal on every database; `Some(false)` when it does not
/// (a counter-model, a timeout, `unknown`, or a solver that would not take its time limit -- never
/// a disproof); `None` when the rung does not apply to one of them.
pub fn prove(a: &UTerm, widths_a: &HashMap<u32, usize>, b: &UTerm, widths_b: &HashMap<u32, usize>) -> Option<bool> {
    if !applicable(a) || !applicable(b) {
        return None;
    }
    let mut enc = Encoder::new();
    let ea = enc.count(a, Side::A, widths_a)?;
    let eb = enc.count(b, Side::B, widths_b)?;
    let mut claims = enc.background();
    claims.push(ea.eq(&eb).not());
    Some(check(&claims, TIMEOUT_MS) == SatResult::Unsat)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solver::translate::OUT_VAR_ID;
    use crate::solver::uterm::PredKind;
    use std::rc::Rc;

    fn col(i: u32, v: u32) -> UTerm {
        UTerm::Var(UVar::proj(i, UVar::Base(v)))
    }

    fn eq(a: UTerm, b: UTerm) -> UTerm {
        UTerm::Pred { kind: PredKind::Eq, args: vec![a, b] }
    }

    fn mul(fs: Vec<UTerm>) -> UTerm {
        UTerm::Mul(fs.into_iter().map(Rc::new).collect())
    }

    fn exists(v: u32, body: UTerm) -> UTerm {
        UTerm::Squash(Rc::new(UTerm::Sum { vars: vec![UVar::Base(v)], body: Rc::new(body) }))
    }

    fn table(name: &str, v: u32) -> UTerm {
        UTerm::Table { name: name.into(), var: UVar::Base(v) }
    }

    fn k(n: i64) -> UTerm {
        UTerm::Const(UConst::Int(n))
    }

    #[test]
    fn a_bag_sum_at_the_top_is_not_applicable() {
        let t = UTerm::Sum { vars: vec![UVar::Base(0)], body: Rc::new(table("r", 0)) };
        assert!(!applicable(&t));
        assert!(applicable(&exists(0, table("r", 0))));
    }

    #[test]
    fn a_condition_implied_inside_an_exists_is_proved_redundant() {
        // T(out)·‖∃y S(y)·[y.0 = out.0]·[out.0 = 1]‖  vs  T(out)·‖∃y S(y)·[y.0 = 1]·[out.0 = 1]‖
        let out = OUT_VAR_ID;
        let a = mul(vec![table("t", out), exists(0, mul(vec![table("s", 0), eq(col(0, 0), col(0, out)), eq(col(0, out), k(1))]))]);
        let b = mul(vec![table("t", out), exists(0, mul(vec![table("s", 0), eq(col(0, 0), k(1)), eq(col(0, out), k(1))]))]);
        let w = HashMap::from([(0, 1), (out, 1)]);
        assert_eq!(prove(&a, &w, &b, &w), Some(true));
    }

    #[test]
    fn different_constants_are_not_confused() {
        let out = OUT_VAR_ID;
        let a = mul(vec![table("t", out), eq(col(0, out), k(1))]);
        let b = mul(vec![table("t", out), eq(col(0, out), k(2))]);
        let w = HashMap::from([(out, 1)]);
        assert_eq!(prove(&a, &w, &b, &w), Some(false));
    }

    /// Four pigeons in three holes, no two in one: false, and Z3 has to search to see it.
    fn pigeons() -> Vec<Bool> {
        use z3::ast::Int;
        let holes: Vec<Int> = (0..4).map(|i| Int::new_const(format!("pigeon{i}"))).collect();
        let mut claims = Vec::new();
        for (i, hole) in holes.iter().enumerate() {
            claims.push(hole.ge(Int::from_i64(1)));
            claims.push(hole.le(Int::from_i64(3)));
            claims.extend(holes[..i].iter().map(|other| hole.eq(other).not()));
        }
        claims
    }

    /// Z3's count of the work done so far in the context `probe` lives in. A solver's first
    /// reading sets it up, which counts too, so two readings to compare come from one solver.
    fn work(probe: &Solver) -> u64 {
        let entry = probe.get_statistics().entries().find(|e| e.key == "rlimit count");
        entry.map_or(0, |e| match e.value {
            z3::StatisticsValue::UInt(n) => u64::from(n),
            z3::StatisticsValue::Double(n) => n as u64,
        })
    }

    /// `check`, in place: what the rungs did before #599.
    fn check_here(claims: &[Bool]) -> SatResult {
        let solver = solver(TIMEOUT_MS).expect("Z3 takes the time limit and the seed");
        claims.iter().for_each(|claim| solver.assert(claim));
        solver.check()
    }

    #[test]
    fn a_check_answers_what_one_made_in_place_answers() {
        use z3::ast::Int;
        let x = Int::new_const("x");
        let positive = [x.gt(Int::from_i64(0))];
        assert_eq!(check(&positive, TIMEOUT_MS), SatResult::Sat);
        assert_eq!(check(&[], TIMEOUT_MS), SatResult::Sat);
        assert_eq!(check(&pigeons(), TIMEOUT_MS), SatResult::Unsat);
        assert_eq!(check_here(&pigeons()), SatResult::Unsat);
    }

    #[test]
    fn a_check_leaves_the_context_of_its_claims_as_it_was() {
        let claims = pigeons();
        let probe = Solver::new();
        let before = work(&probe);
        assert_eq!(check(&claims, TIMEOUT_MS), SatResult::Unsat);
        assert_eq!(work(&probe), before, "the check ran in the context its claims were built in");
        // A check made in place is seen in that count, which is what the line above rests on.
        assert_eq!(check_here(&claims), SatResult::Unsat);
        assert!(work(&probe) > before);
    }

    #[test]
    fn a_check_takes_the_same_work_whatever_was_checked_before_it() {
        // The answer and the work of the pigeons' check, made as `check` makes it.
        let pigeons_take = || {
            let ask = |claims: Vec<Bool>| (check_here(&claims), work(&Solver::new()));
            apart(&pigeons(), ask)
        };
        let first = pigeons_take();
        assert_eq!(first.0, SatResult::Unsat);
        assert!(first.1 > 0);
        // Other checks in between, in this thread's context and out of it, change nothing.
        for round in 0..8 {
            use z3::ast::Int;
            let n = Int::new_const(format!("n{round}"));
            let between = [n.gt(Int::from_i64(round)), n.lt(Int::from_i64(round + 2))];
            assert_eq!(check_here(&between), SatResult::Sat);
            assert_eq!(check(&between, TIMEOUT_MS), SatResult::Sat);
            assert_eq!(pigeons_take(), first);
        }
    }
}
