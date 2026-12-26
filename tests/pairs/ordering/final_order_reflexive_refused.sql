-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent-unordered
-- expect frontend: reflexive-unordered
-- expect fuzz: no-counterexample-unordered
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #474: a pair the lowering refuses (a window function) and the reflexivity check
--   settles, which compares the two sides without the ORDER BY each ends in. The order is
--   compared apart, on the two trees
-- witness: t = {(1, 1, 0), (2, 2, 0)}: A returns (1, 1), (2, 2) and B returns (2, 2), (1, 1)
-- argument: both are one query's rows, sorted
create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "b" INTEGER);
SELECT "a", row_number() OVER (ORDER BY "id") FROM "t" ORDER BY "a";
SELECT "a", row_number() OVER (ORDER BY "id") FROM "t" ORDER BY "a" DESC;
