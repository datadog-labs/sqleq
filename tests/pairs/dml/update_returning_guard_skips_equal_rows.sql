-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: model
-- expect lean: unsupported
-- origin: a pair of two goals, of which the first holds: the two leave one table, and a prover
--   that answers the plan's goals one by one must not call the pair proved on the first
-- witness: t = {(1, 1, 2)}: both leave t as it is, and A returns one row where B returns none
create table "t" ("id" INTEGER, "a" INTEGER, "b" INTEGER NOT NULL, unique ("id"));
UPDATE "t" SET "a" = 1 WHERE "b" = 2 RETURNING "a";
UPDATE "t" SET "a" = 1 WHERE "b" = 2 AND "a" IS DISTINCT FROM 1 RETURNING "a";
