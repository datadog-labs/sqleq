-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: not-comparable
-- expect qed: proved
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- origin: issue #433: the same mistake of PostgreSQL 17 under an ORDER BY with a LIMIT. It sorts
--   A's rows without a, which the WHERE makes a constant to its planner, so over t = {(7)} 17.11
--   returns (7) for A; 18.7 returns (NULL), as both return for B, where the ORDER BY is a level up
-- argument: ROLLUP (a) always returns the total's row, whose a is NULL, and NULLS FIRST puts it
--   first, before the row 7; no other row is NULL since the WHERE keeps no NULL a. Both sides are
--   that one row
create table "t" ("a" INTEGER);
SELECT "a" FROM "t" WHERE "a" = 7 GROUP BY ROLLUP ("a") ORDER BY "a" NULLS FIRST LIMIT 1;
SELECT "a" FROM (SELECT "a" FROM "t" WHERE "a" = 7 GROUP BY ROLLUP ("a")) AS "s" ORDER BY "a" NULLS FIRST LIMIT 1;
