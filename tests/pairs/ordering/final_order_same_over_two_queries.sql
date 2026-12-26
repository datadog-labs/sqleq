-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: proved
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- origin: issue #474: two different queries proved to return the same rows, both sorted by the
--   same two returned columns in the same directions: the proof of the rows is a proof of the
--   list
-- argument: over the integers a > 0 is a >= 1, and both sides sort by b descending, then a
create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "b" INTEGER);
SELECT "a", "b" FROM "t" WHERE "a" > 0 ORDER BY "b" DESC, "a";
SELECT "a", "b" FROM "t" WHERE "a" >= 1 ORDER BY 2 DESC, 1;
