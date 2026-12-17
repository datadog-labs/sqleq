-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: not-comparable
-- expect qed: no-proof
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- origin: issue #433: PostgreSQL 17 returns B without the total's row, and its rows made a
--   counterexample of a pair that is proved. Over t = {(7)} 17.11 returns (7) for B, and 18.7
--   returns (7), (NULL), as both return for A. The fuzz gives a level that 17 computes wrongly no
--   verdict
-- argument: WHERE a = 7 keeps only rows whose a is 7, so CUBE (a) returns the row 7, where there
--   is such a row, and the total's row, NULL: no two rows are alike and DISTINCT drops none
create table "t" ("a" INTEGER);
SELECT "a" FROM "t" WHERE "a" = 7 GROUP BY CUBE ("a");
SELECT DISTINCT "a" FROM "t" WHERE "a" = 7 GROUP BY CUBE ("a");
