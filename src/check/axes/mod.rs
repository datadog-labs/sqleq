// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The axes that run after the frontend's pass (and the QED prover's), each over every case at once.

pub mod cvc5;
pub mod fuzz;
pub mod lean;
pub mod solver;

/// What is wrong with a claim in `rec`, the row of a driver that reads the plan, on a case written
/// in `dialect`: the row does not say the plan was read under that dialect. `None` when it does.
///
/// A driver echoes the dialect of the plan it read, when that is not PostgreSQL
/// ([`crate::ir::dialect`]). A build older than the field echoes nothing, and its proof of a plan
/// lowered under MySQL is a proof by a prover that never knew which SQL it was about: not counted,
/// whatever the plan's operators happen to mean today.
pub(crate) fn other_dialect(rec: &serde_json::Value, dialect: crate::Dialect) -> Option<String> {
    let said = rec.get("dialect").and_then(serde_json::Value::as_str).unwrap_or(crate::Dialect::Postgres.name());
    (said != dialect.name()).then(|| {
        format!("the driver answered about the pair as {said} reads it, and the case is written in {}", dialect.name())
    })
}
