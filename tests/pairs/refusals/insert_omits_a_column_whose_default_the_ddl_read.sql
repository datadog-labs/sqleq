-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: Postgres reads a string default of a date or time type when the DDL runs, and the same
--   string in a row when the statement runs, so such a default is not written in the row for a
--   column the statement leaves out (docs/SOUNDNESS.md)
-- witness: t made at noon, t = {}, both statements run at one, $1 = 1: A adds (1, noon), B adds
--   (1, one)
create table "t" ("id" INTEGER, "at" TIMESTAMPTZ DEFAULT 'now');
INSERT INTO t (id) VALUES ($1);
INSERT INTO t (id, at) VALUES ($1, 'now');
