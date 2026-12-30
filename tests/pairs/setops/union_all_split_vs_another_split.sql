-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- origin: two sums over "t" against two that match no one to one: each side is the table, split
--   at another value
-- argument: on every row exactly one of d > n and (d > n) IS NOT TRUE holds, whatever n is, so
--   each side returns "c" of every row once
create table "t" ("c" INTEGER, "d" INTEGER);
SELECT "c" FROM "t" WHERE "d" > 5 UNION ALL SELECT "c" FROM "t" WHERE ("d" > 5) IS NOT TRUE;
SELECT "c" FROM "t" WHERE "d" > 0 UNION ALL SELECT "c" FROM "t" WHERE ("d" > 0) IS NOT TRUE;
