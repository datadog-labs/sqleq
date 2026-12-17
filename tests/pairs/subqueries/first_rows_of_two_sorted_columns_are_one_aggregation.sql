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
-- origin: issue #415, shape 3, in the form with two columns: each scalar subquery reads the first
--   row of its own sorted column, and the row of the two is one aggregation over the queue's
--   rows. The frontend lowers each subquery as the aggregate it is and the row of them as one
--   aggregation, so the two statements are one plan
-- argument: "queue" is one value under the filter and orders nothing, so each slice keeps the least
--   value of its column among the rows that have one; min skips the NULLs the IS NOT NULL drops.
--   With no such row the subquery is NULL, as min is. An aggregation with no GROUP BY is one row
--   whatever it reads, so the row of subqueries and the row of aggregates are the same row
create table "jobs" ("id" INTEGER PRIMARY KEY, "queue" TEXT NOT NULL, "lane" INTEGER, "ready_at" TIMESTAMPTZ);
SELECT min("lane"), min("ready_at") FROM "jobs" WHERE "queue" = $1;
SELECT (SELECT "lane" FROM "jobs" WHERE "queue" = $1 AND "lane" IS NOT NULL ORDER BY "queue", "lane" ASC LIMIT 1), (SELECT "ready_at" FROM "jobs" WHERE "queue" = $1 AND "ready_at" IS NOT NULL ORDER BY "queue", "ready_at" ASC LIMIT 1);
