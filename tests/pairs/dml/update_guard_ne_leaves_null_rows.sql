-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: the near miss of update_guard_skips_rows_holding_the_value.sql: a prover that reads the
--   guard's CASE as a selection must not take <> for IS DISTINCT FROM
-- witness: t = {(1, NULL)}, $1 = 1, $2 = 5: A stores 5, and B leaves NULL, since NULL <> 5 is
--   unknown
create table "t" ("id" INTEGER, "c" INTEGER, unique ("id"));
UPDATE "t" SET "c" = $2 WHERE "id" = $1;
UPDATE "t" SET "c" = $2 WHERE "id" = $1 AND "c" <> $2;
