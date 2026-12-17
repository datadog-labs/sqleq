-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect qed: proved-literal
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #415, shape 3: the first row of a sorted column, read through a scalar subquery,
--   against the column's minimum. The slice's order is not total (two jobs can be ready at one
--   time), so sqleq-fuzz took the pair for nondeterministic and skipped it. The rows that tie
--   return one value, though: a slice that returns only what it is sorted by is determined.
--   The frontend now lowers the subquery as the aggregate it is, so the two are one plan
-- argument: the slice keeps the row with the least ready_at among the queue's rows that have one
--   ("queue" is one value there, so it orders nothing), and min skips the NULLs the IS NOT NULL
--   drops. With no such row the subquery is NULL, as min is
create table "jobs" ("id" INTEGER PRIMARY KEY, "queue" TEXT NOT NULL, "lane" INTEGER, "ready_at" TIMESTAMPTZ);
SELECT min("ready_at") FROM "jobs" WHERE "queue" = $1;
SELECT (SELECT "ready_at" FROM "jobs" WHERE "queue" = $1 AND "ready_at" IS NOT NULL ORDER BY "queue", "ready_at" ASC LIMIT 1);
