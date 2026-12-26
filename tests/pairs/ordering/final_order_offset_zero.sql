-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent-unordered
-- expect frontend: emit
-- expect fuzz: no-counterexample-unordered
-- expect qed: no-proof
-- expect sqleq-solver: proved-unordered
-- expect cvc5: unsupported
-- expect lean: unsupported
-- origin: issue #474: a slice does not settle the order of what it returns. OFFSET 0 drops no
--   row, so the two sides return the same rows, in two orders
-- witness: t = {(1, 1, 0), (2, 2, 0)}: A returns 1, 2 and B returns 2, 1
-- argument: OFFSET 0 drops nothing, so both are the rows of t.a, sorted
create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "b" INTEGER);
SELECT "a" FROM "t" ORDER BY "a" OFFSET 0;
SELECT "a" FROM "t" ORDER BY "a" DESC OFFSET 0;
