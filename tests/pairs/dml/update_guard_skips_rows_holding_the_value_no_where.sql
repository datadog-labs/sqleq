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
-- origin: the pair of update_guard_skips_rows_holding_the_value.sql without a WHERE, which
--   sqleq-solver proved under no numbering while "c" may be NULL: one side stores $1 as it is
--   and the other a CASE whose nullness is a sum of 0/1 terms
-- argument: a row the guard skips holds $1 already, or is NULL where $1 is, so storing $1 in it
--   changes nothing; IS DISTINCT FROM is never unknown, so no other row is skipped
create table "t" ("id" INTEGER, "c" TEXT, unique ("id"));
UPDATE "t" SET "c" = $1;
UPDATE "t" SET "c" = $1 WHERE "c" IS DISTINCT FROM $1;
