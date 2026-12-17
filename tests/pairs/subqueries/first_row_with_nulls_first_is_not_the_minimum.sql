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
-- origin: issue #415, shape 3: an ascending slice that asks for NULLS FIRST over a column that may be
--   NULL. It is not lowered as the aggregate and must not be proved equal to it
-- witness: jobs = {(1, 'a', NULL, NULL), (2, 'a', 1, NULL)}, $1 = 'a': min is 1, the slice reads the
--   NULL row first and returns NULL
create table "jobs" ("id" INTEGER PRIMARY KEY, "queue" TEXT NOT NULL, "lane" INTEGER, "ready_at" TIMESTAMPTZ);
SELECT min("lane") FROM "jobs" WHERE "queue" = $1;
SELECT (SELECT "lane" FROM "jobs" WHERE "queue" = $1 ORDER BY "lane" NULLS FIRST LIMIT 1);
