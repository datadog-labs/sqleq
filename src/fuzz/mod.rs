// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! `sqleq-fuzz` — a license-clean concrete differential tester: a SQL *non-equivalence* disprover.
//!
//! For a query pair `(A, B)` under a schema, it generates small **valid** random database instances
//! (honouring NOT NULL and every UNIQUE / PRIMARY KEY / UNIQUE INDEX, empty tables included), binds
//! `$N` params to random typed values consistently across A and B, holds `now()`/`current_*` to one
//! instant per trial and skips nondeterministic functions, runs both statements on PostgreSQL ([`pg`]) — or,
//! with `--engine duckdb`, on DuckDB, as DuckDB evaluates them (`test_pair`) — and
//! compares outputs as **sorted multisets** (bag semantics — an ORDER BY-only difference never
//! counts). SELECT pairs compare result sets; UPDATE/DELETE/INSERT pairs compare final table
//! state, and the returned rows too when both sides carry RETURNING. A pair with no one observable to
//! compare — a query against a mutation, RETURNING on one side only, an EXPLAIN — is
//! `NOT-COMPARABLE` instead. Any difference on a valid, deterministic instance is a **sound
//! counterexample** ⇒ the pair is non-equivalent, under the semantics of the engine that found it:
//! Postgres's for the Postgres engine, DuckDB's for the DuckDB one.
//!
//! A third engine, `--engine mysql`, runs a pair of `SELECT` statements on a MySQL 8.4 server as
//! MySQL reads them (the `my` module, behind the `mysql` feature): its verdicts are claims about
//! MySQL's semantics, under the settings that module pins. It binds no parameter and runs no
//! mutation, so what is said below of `$N` and of `INSERT` is said of the other two.
//!
//! A fourth, `--engine sqlite`, runs a pair of `SELECT` statements on the SQLite 3.55.0 compiled
//! into the binary, as SQLite reads them (the `lite` module, behind the `sqlite` feature), on rows
//! of the kinds their columns declare: its verdicts are claims about that SQLite and those rows.
//! It binds no parameter and runs no mutation either.
//!
//! Binding `$N` to one value for the pair is an assumption, not a given — the row does not record which
//! of A's placeholders the application fills from the same value as which of B's. Where the two queries
//! mention different sets of `$N`, that assumption is visibly wrong and no verdict is available in
//! either direction: substituting one value compares two queries the caller never paired, so a
//! difference is not a counterexample and an agreement is not evidence. Those pairs report
//! `PARAM-MISALIGNED` ([`patterns::misalignment`], `test_pair`).
//!
//! One shape of pair is bound another way. An `INSERT … VALUES` against an `INSERT … SELECT * FROM
//! unnest(…)` has a value at `$1` on one side and an array on the other, so the Postgres engine runs
//! it under the gather rule the Lean axis proves under: the `unnest` side's arrays are built from the
//! values drawn for the `VALUES` side ([`gather`]). It answers `NOT-EQUIVALENT-GATHER` or
//! `NO-COUNTEREXAMPLE-GATHER`, never a claim about index binding.
//!
//! Every soundness rule a verdict rests on is enforced here rather than assumed of the caller:
//! uniqueness enforcement, time freezing, LIMIT/OFFSET handling, array canonicalization, the
//! cardinality-only rule, and value-from-data param biasing. `README.md` states each one.

pub mod constraints;
// DuckDB, the other engine, behind the off-by-default `duckdb` feature.
#[cfg(feature = "duckdb")]
pub mod duck;
pub mod forms;
pub mod gather;
pub mod gen;
pub mod lex;
pub mod limits;
pub mod links;
// SQLite 3.55.0, the fourth engine, compiled in behind the off-by-default `sqlite` feature.
#[cfg(feature = "sqlite")]
pub mod lite;
pub mod literals;
// MySQL 8.4, the third engine, behind the off-by-default `mysql` feature.
#[cfg(feature = "mysql")]
pub mod my;
pub mod pair;
pub mod patterns;
pub mod pg;
pub mod rewrite;
pub mod schema;
pub mod typing;

pub use pair::{Config, Further, Verdict};
#[cfg(feature = "duckdb")]
pub use pair::test_pair;
