-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent-unordered
-- expect frontend: emit-reflexive-unordered
-- expect fuzz: nondet-skip
-- expect qed: proved-literal-unordered
-- expect sqleq-solver: proved-literal-unordered
-- expect cvc5: proved-literal-unordered
-- expect lean: unsupported
-- origin: issue #474: the two sides sort by random(), spelled alike but for the direction's
--   default. One expression over one query is one value on every row, and a call whose value
--   differs from call to call is not: the two are one list only where they are one query
-- witness: t = {(1, 1, 1), (2, 2, 2)}: A returns 1, 2 on a run on which B returns 2, 1
-- argument: both are the rows of t.a
create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "b" INTEGER);
SELECT "a" FROM "t" ORDER BY random();
SELECT "a" FROM "t" ORDER BY random() ASC;
