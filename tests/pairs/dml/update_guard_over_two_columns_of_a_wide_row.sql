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
-- origin: issue #237: sqleq-solver proved this guard over two columns once any of three other
--   nullable columns was dropped from the table, and not over the table as it is
-- argument: a row with id = $3 that the guard skips has s3 IS NOT DISTINCT FROM $1 and
--   n IS NOT DISTINCT FROM $2 already, so setting the two changes nothing
create table "t" ("j1" JSONB, "s1" TEXT, "id" UUID PRIMARY KEY, "j2" JSONB, "n" INTEGER, "s2" TEXT, "ts" TIMESTAMP, "s3" TEXT NOT NULL, "s4" TEXT NOT NULL);
UPDATE "t" SET "s3" = $1, "n" = $2 WHERE "id" = $3;
UPDATE "t" SET "s3" = $1, "n" = $2 WHERE "id" = $3 AND ("s3" IS DISTINCT FROM $1 OR "n" IS DISTINCT FROM $2);
