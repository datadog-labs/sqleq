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
-- origin: issue #474: both sides sort by b, which neither returns. The frontend does not compare
--   a key that is no returned column of two different queries, so its proof is of the rows
--   alone: less than is true here
-- argument: WHERE true keeps every row, and both sides sort by t.b
create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "b" INTEGER);
SELECT "a" FROM "t" ORDER BY "b";
SELECT "a" FROM "t" WHERE true ORDER BY "b";
