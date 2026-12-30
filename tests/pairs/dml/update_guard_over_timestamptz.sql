-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: proved
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #237: sqleq-solver proved this guard over an integer column and not over a
--   timestamptz one
-- argument: a row with id = $2 that the guard skips has closed_at IS NOT DISTINCT FROM $1 already,
--   so setting it to $1 changes nothing
create table "account" ("id" INTEGER PRIMARY KEY, "closed_at" TIMESTAMPTZ, "n" INTEGER);
UPDATE "account" SET "closed_at" = $1 WHERE "id" = $2;
UPDATE "account" SET "closed_at" = $1 WHERE "id" = $2 AND "closed_at" IS DISTINCT FROM $1;
