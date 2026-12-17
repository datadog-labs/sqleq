-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: unsupported
-- expect cvc5: unsupported
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #415: a slice with no ORDER BY at all, under a scalar subquery. Every row ties
--   with every other, and every row is the same row here, since the select list reads no column:
--   the slice is determined, and sqleq-fuzz compares the pair where it skipped it
-- argument: the subquery is 1 when some job is in the queue and NULL when none is, so IS NOT
--   NULL says whether one is, which is EXISTS
create table "jobs" ("id" INTEGER PRIMARY KEY, "queue" TEXT NOT NULL, "lane" INTEGER, "ready_at" TIMESTAMPTZ);
SELECT (SELECT 1 FROM "jobs" WHERE "queue" = $1 LIMIT 1) IS NOT NULL;
SELECT EXISTS (SELECT 1 FROM "jobs" WHERE "queue" = $1);
