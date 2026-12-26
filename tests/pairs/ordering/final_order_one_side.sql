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
-- origin: issues #473 and #474: an ORDER BY on one side only. B returns its rows in no stated
--   order, so nothing shows the two lists are one
-- witness: t = {(1, 2, 0), (2, 1, 0)}, inserted in that order: A returns 1, 2 and PostgreSQL 17
--   returns 2, 1 for B
-- argument: A is B sorted
create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "b" INTEGER);
SELECT "a" FROM "t" ORDER BY "a";
SELECT "a" FROM "t";
