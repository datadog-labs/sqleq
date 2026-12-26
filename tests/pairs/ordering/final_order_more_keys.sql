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
-- origin: issues #473 and #474: B orders the rows that tie on a, which A leaves in any order
-- witness: t = {(1, 1, 2), (2, 1, 1)}, inserted in that order: B returns (1, 1), (1, 2), and
--   PostgreSQL 17 returns (1, 2), (1, 1) for A
-- argument: both are the rows of t, sorted
create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "b" INTEGER);
SELECT "a", "b" FROM "t" ORDER BY "a";
SELECT "a", "b" FROM "t" ORDER BY "a", "b";
