-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent-unordered
-- expect frontend: emit-reflexive-unordered
-- expect fuzz: no-counterexample-unordered
-- expect qed: proved-literal-unordered
-- expect sqleq-solver: proved-literal-unordered
-- expect cvc5: proved-literal-unordered
-- expect lean: unsupported
-- origin: issues #473 and #474: two sides that sort by two columns are one plan, and one list
--   only where the two columns order the rows alike
-- witness: t = {(1, 1, 2), (2, 2, 1)}: A returns (1, 2), (2, 1) and B returns (2, 1), (1, 2)
-- argument: both are the rows of t, sorted
create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "b" INTEGER);
SELECT "a", "b" FROM "t" ORDER BY "a";
SELECT "a", "b" FROM "t" ORDER BY "b";
