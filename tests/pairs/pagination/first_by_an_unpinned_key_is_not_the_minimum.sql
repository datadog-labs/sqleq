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
-- origin: issue #415, shape 3: the same slice sorted by a column nothing pins ahead of the one it
--   returns, so its first row is the first lane's and not the earliest. Rows that tie on every
--   key still return one value, so the slice is determined and sqleq-fuzz compares it, where it
--   skipped the pair as nondeterministic
-- witness: jobs = {(1, 'a', 1, '2020-01-02'), (2, 'a', 2, '2020-01-01')}, $1 = 'a': A yields
--   2020-01-01, B yields 2020-01-02, the time of lane 1
create table "jobs" ("id" INTEGER PRIMARY KEY, "queue" TEXT NOT NULL, "lane" INTEGER, "ready_at" TIMESTAMPTZ);
SELECT min("ready_at") FROM "jobs" WHERE "queue" = $1;
SELECT (SELECT "ready_at" FROM "jobs" WHERE "queue" = $1 AND "ready_at" IS NOT NULL ORDER BY "queue", "lane", "ready_at" ASC LIMIT 1);
