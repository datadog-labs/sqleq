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
-- origin: issue #237's negative: the guard reads a column the update does not set, so it skips
--   rows the unguarded update changes
-- witness: account = {(1, NULL, 0)}, $1 = '2026-01-01 00:00:00+00', $2 = 1: A stores $1, and B
--   skips the row, since its n is not distinct from 0
create table "account" ("id" INTEGER PRIMARY KEY, "closed_at" TIMESTAMPTZ, "n" INTEGER);
UPDATE "account" SET "closed_at" = $1 WHERE "id" = $2;
UPDATE "account" SET "closed_at" = $1 WHERE "id" = $2 AND "n" IS DISTINCT FROM 0;
