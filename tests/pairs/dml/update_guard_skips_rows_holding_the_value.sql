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
-- origin: sqleq-solver proved this pair under some numberings of its two parameters and not under
--   others: the nullness of the guarded side's CASE is a sum of 0/1 terms, which made the stored
--   value an uninterpreted sum whose summands the normalizer orders by the names in them
-- argument: a row the guard skips holds $2 already, or is NULL where $2 is, so storing $2 in it
--   changes nothing; IS DISTINCT FROM is never unknown, so no other row is skipped
create table "t" ("id" INTEGER, "c" INTEGER, unique ("id"));
UPDATE "t" SET "c" = $2 WHERE "id" = $1;
UPDATE "t" SET "c" = $2 WHERE "id" = $1 AND "c" IS DISTINCT FROM $2;
