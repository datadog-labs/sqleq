-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample-unordered
-- expect qed: proved-unordered
-- expect sqleq-solver: proved-unordered
-- expect cvc5: proved-unordered
-- expect lean: unsupported
-- origin: issue #474: both sides sort by a char(n) column neither returns. A plan that returns
--   one is refused (its = is no prover's equality), so the key is no column of this plan: the
--   plan is the pair's own, of the rows alone, and its order was not compared
-- argument: WHERE true keeps every row, and both sides sort by t.c
create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "c" CHAR(3));
SELECT "a" FROM "t" ORDER BY "c";
SELECT "a" FROM "t" WHERE true ORDER BY "c";
