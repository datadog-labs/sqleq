-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: under one ON CONFLICT clause the two statements' rows are compared as values, so a
--   cell written in two ways is the prover's to show equal
-- argument: COALESCE($2, 0) is $2 where it is not NULL and 0 where it is, which is what the CASE
--   says
create table "t" ("k" INTEGER, "v" INTEGER, unique ("k"));
INSERT INTO t (k, v) VALUES ($1, COALESCE($2, 0)) ON CONFLICT (k) DO UPDATE SET v = excluded.v;
INSERT INTO t (k, v) VALUES ($1, CASE WHEN $2 IS NULL THEN 0 ELSE $2 END) ON CONFLICT (k) DO UPDATE SET v = excluded.v;
