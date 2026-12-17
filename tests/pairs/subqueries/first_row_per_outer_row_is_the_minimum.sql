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
-- origin: issue #415, shape 3, under a row of an enclosing query: the subquery is read once for
--   each job, over the jobs of its queue
-- argument: for each outer row the slice keeps the least ready_at of that queue's rows, NULLs last,
--   which is what min returns for them
create table "jobs" ("id" INTEGER PRIMARY KEY, "queue" TEXT NOT NULL, "lane" INTEGER, "ready_at" TIMESTAMPTZ);
SELECT "j"."id", (SELECT min("r"."ready_at") FROM "jobs" "r" WHERE "r"."queue" = "j"."queue") FROM "jobs" "j";
SELECT "j"."id", (SELECT "r"."ready_at" FROM "jobs" "r" WHERE "r"."queue" = "j"."queue" ORDER BY "r"."ready_at" LIMIT 1) FROM "jobs" "j";
