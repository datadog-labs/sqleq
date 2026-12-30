-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: proved
-- expect lean: unsupported
-- origin: one sum over "t" against two: sqleq-solver's bag congruence rung matched sums of terms
--   one to one only, so a CASE was never its own split into a UNION ALL
-- argument: on every row exactly one of d > 0 and (d > 0) IS NOT TRUE holds, so each row is in
--   exactly one branch, with the value the CASE gives it
create table "t" ("c" INTEGER, "d" INTEGER);
SELECT CASE WHEN "d" > 0 THEN "c" ELSE "d" END FROM "t";
SELECT "c" FROM "t" WHERE "d" > 0 UNION ALL SELECT "d" FROM "t" WHERE ("d" > 0) IS NOT TRUE;
