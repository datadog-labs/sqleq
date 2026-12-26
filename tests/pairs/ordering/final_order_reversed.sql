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
-- origin: issues #473 and #474: the ORDER BY a query ends in is no part of the plan, so the two
--   sides are one plan, and were proved equivalent though they return their rows in two orders
-- witness: t = {(1, 1, 0), (2, 2, 0)}: A returns 1, 2 and B returns 2, 1
-- argument: both are the rows of t.a, sorted
create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "b" INTEGER);
SELECT "a" FROM "t" ORDER BY "a";
SELECT "a" FROM "t" ORDER BY "a" DESC;
