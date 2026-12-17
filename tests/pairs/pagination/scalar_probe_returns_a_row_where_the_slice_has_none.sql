-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: unsupported
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #415: a slice that returns only a column its WHERE pins, with no ORDER BY, is
--   determined: one value, if any row has it. Under a scalar subquery sqleq-fuzz skipped the
--   pair as nondeterministic; it now runs both sides and finds the difference
-- witness: jobs = {}, $1 = 'a': A yields one row, (NULL), and B yields none
create table "jobs" ("id" INTEGER PRIMARY KEY, "queue" TEXT NOT NULL, "lane" INTEGER, "ready_at" TIMESTAMPTZ);
SELECT (SELECT "queue" FROM "jobs" WHERE "queue" = $1 LIMIT 1);
SELECT "queue" FROM "jobs" WHERE "queue" = $1 LIMIT 1;
