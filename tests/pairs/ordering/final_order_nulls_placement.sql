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
-- origin: issues #473 and #474: one key in one direction, and the NULLs first on one side and
--   last (the default of ASC) on the other
-- witness: t = {(1, NULL, 0), (2, 1, 0)}: A returns NULL, 1 and B returns 1, NULL
-- argument: both are the rows of t.a, sorted
create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "b" INTEGER);
SELECT "a" FROM "t" ORDER BY "a" NULLS FIRST;
SELECT "a" FROM "t" ORDER BY "a";
