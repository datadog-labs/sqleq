// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! A Rust rewrite of SQLSolver's equivalence-checking proof engine, and what the `sqleq-solver`
//! axis asks. The binary, `sqleq-solver`, reads a file of jobs and writes a file of result rows
//! (`src/bin/sqleq-solver.rs`): the command line and the JSONL of `IrDriver`, the bridge to the
//! original that this repository carried until the JVM cross-check was removed.
//!
//! Deliberately excluded: SQLSolver's superoptimizer/rule-mining subsystem and all SQL-text
//! parsing -- neither is reachable from the `Verification.verify(RelNode, RelNode, Schema)` entry
//! point the JVM bridge called, and our own frontend already produces the `Input` JSON this crate
//! deserializes instead of SQL text.
//!
//! The pipeline, one module per stage: `ir` parses the `Input` JSON; `translate` turns each side
//! into a U-expression (`uterm`), with SQL's three-valued logic kept explicit; `normalize` rewrites
//! both sides toward a canonical sum-of-products form, using the schemas' integrity constraints
//! (`ic`); `alpha` compares them up to renaming of bound variables (SQLSolver's rung 2);
//! `setsolver` hands set-shaped leftovers to Z3 (rung 3); `bagsolver` matches the two terms'
//! structure under bag semantics and has Z3 decide only their 0/1 parts, a rung SQLSolver does not
//! have; `smt` is the Z3 encoding the last two share; `prove` is the ladder over all of it.
//! Row slices are read where the IR settles them: `card` finds the relations that return at most
//! one row, over which a `LIMIT` keeps everything, and `opaque` replaces the same slice (or opaque
//! aggregate) of equal sources on the two sides by one shared table before translation.
//! `eval` evaluates a term on a small concrete database, which is how the tests check that a
//! rewrite preserves meaning. SQLSolver's LIA* rung is not rewritten. What it adds is mostly
//! reasoning across summands (a disjoint `OR` against a `UNION ALL`), and its integer reading of
//! dates and timestamps does not hold in Postgres: `'infinity'::date + 1` is `infinity`. The IR
//! names every temporal operation and conversion (`q_arith_add_date_integer`,
//! `q_conv_date_timestamp` and the like), which is what such a rung would have to interpret,
//! infinities included.

pub mod alpha;
pub mod bagsolver;
// The cardinality analysis and the congruence for unread nodes are the crate's own, which
// sqleq-cvc5 asks too; re-exported so this module's paths read as they always have.
pub use crate::card;
pub mod eval;
pub mod ic;
// The IR reader is the crate's own `ir`, which sqleq-cvc5 reads too; re-exported so this module's
// `ir::` paths read as they always have.
pub use crate::ir;
pub mod normalize;
pub use crate::opaque;
pub mod prove;
pub mod setsolver;
pub mod smt;
pub mod translate;
pub mod uterm;

#[cfg(test)]
mod smoke_tests {
    use std::time::{Duration, Instant};
    use z3::ast::Int;
    use z3::{SatResult, Solver};

    /// Z3 links and answers a trivial query.
    #[test]
    fn z3_links_and_answers() {
        let solver = Solver::new();

        // x + 1 == x is unsat for any integer x.
        let x = Int::new_const("x");
        let one = Int::from_i64(1);
        solver.assert((&x + &one).eq(&x));
        assert_eq!(solver.check(), SatResult::Unsat);

        // x == 5 is sat, and the model should say so.
        solver.reset();
        let five = Int::from_i64(5);
        solver.assert(x.eq(&five));
        assert_eq!(solver.check(), SatResult::Sat);
        let model = solver.get_model().expect("sat query must produce a model");
        assert_eq!(model.eval(&x, true).and_then(|v| v.as_i64()), Some(5));
    }

    /// The solver's `timeout` param, which is how `setsolver` bounds each query, is wired up and
    /// doesn't hang the process. This is a smoke test of the mechanism, not a proof it always bites
    /// in time; the driver's per-row cap is the backstop.
    ///
    /// It is also where a Z3 that refuses the time limit or the seed is seen: the two rungs that
    /// ask Z3 then prove nothing, quietly, and this fails.
    #[test]
    fn timeout_param_does_not_hang() {
        let solver = super::setsolver::solver(1).expect("Z3 takes the time limit and the seed");

        let x = Int::new_const("x");
        let y = Int::new_const("y");
        let zero = Int::from_i64(0);
        solver.assert(x.gt(&zero));
        solver.assert(y.gt(&zero));
        solver.assert((&x * &y).eq(Int::from_i64(1_000_003 * 1_000_033)));

        let start = Instant::now();
        let result = solver.check();
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "a 1ms configured timeout should not let this run for seconds"
        );
        // Either answer is acceptable here (Z3 may solve it before the timeout fires); the
        // property under test is that the call returns promptly, not which SatResult comes back.
        let _ = result;
    }
}
