-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: unsupported
-- expect cvc5: unsupported
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #415, shape 3: the negative of last_row_of_a_not_null_column_is_the_maximum. DESC with
--   nothing said sorts NULLs first, and "ready_at" may be NULL, so the subquery is not lowered as
--   the aggregate and must not be proved equal to it
-- witness: jobs = {(1, 'a', NULL, NULL), (2, 'a', NULL, '2020-01-01')}, $1 = 'a': max is
--   2020-01-01, the slice reads the NULL row first and returns NULL
create table "jobs" ("id" INTEGER PRIMARY KEY, "queue" TEXT NOT NULL, "lane" INTEGER, "ready_at" TIMESTAMPTZ);
SELECT max("ready_at") FROM "jobs" WHERE "queue" = $1;
SELECT (SELECT "ready_at" FROM "jobs" WHERE "queue" = $1 ORDER BY "ready_at" DESC LIMIT 1);
