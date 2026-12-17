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
-- origin: issue #415, shape 3, descending: the first row of a column sorted DESC NULLS LAST, read
--   through a scalar subquery, against the column's maximum
-- argument: sorted last, a NULL is the row read only when the queue has no other value, where max
--   is NULL too; with no row at all the subquery is NULL, as max is
create table "jobs" ("id" INTEGER PRIMARY KEY, "queue" TEXT NOT NULL, "lane" INTEGER, "ready_at" TIMESTAMPTZ);
SELECT max("ready_at") FROM "jobs" WHERE "queue" = $1;
SELECT (SELECT "ready_at" FROM "jobs" WHERE "queue" = $1 ORDER BY "ready_at" DESC NULLS LAST LIMIT 1);
