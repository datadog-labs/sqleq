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
-- catalog: inferred-seeded
-- origin: an UPDATE stated as one CASE over the table against the rows it writes beside the rows
--   it leaves. The second branch returns whole rows, which sqleq-solver's normalizer writes with
--   no sum over the table, so the bag congruence rung had nothing to compare row by row
-- argument: on every row exactly one of id = $1 and (id = $1) IS NOT TRUE holds, so each row is in
--   exactly one branch, with the value the CASE gives it
create table "t" ("id" INTEGER, "c" INTEGER);
SELECT "id", CASE WHEN "id" = $1 THEN 5 ELSE "c" END FROM "t";
SELECT "id", 5 FROM "t" WHERE "id" = $1 UNION ALL SELECT "id", "c" FROM "t" WHERE ("id" = $1) IS NOT TRUE;
