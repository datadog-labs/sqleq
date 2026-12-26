-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent-unordered
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: model
-- expect lean: unsupported
-- origin: issue #474: the two sides sort by b and by c, which neither returns. The plan carries
--   each side's key as a column, so no prover proves it. cvc5's model is of that plan: its two
--   queries differ in the key alone, as this pair's do. The fuzzer reads a list by the columns
--   the query returns, and sees no difference here
-- witness: t = {(1, 1, 1, 2), (2, 2, 2, 1)}: A returns 1, 2 and B returns 2, 1
-- argument: both are the rows of t.a
create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "b" INTEGER, "c" INTEGER);
SELECT "a" FROM "t" ORDER BY "b";
SELECT "a" FROM "t" WHERE true ORDER BY "c";
