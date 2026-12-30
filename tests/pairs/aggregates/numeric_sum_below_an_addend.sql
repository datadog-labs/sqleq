-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: a cvc5 proof was about to decide a portfolio verdict, and cvc5 proved this pair: it
--   added the two numerics as reals, of which x + y < y whenever x < 0. A numeric holds NaN,
--   which PostgreSQL orders above every number, and -1 + NaN is NaN, not below NaN. The
--   question a proof answers now leaves a sum over numerics uninterpreted
--   (src/cvc5/translate.rs, `solve`)
-- witness: t = {(1, -1, 'NaN')}: the sum is NaN, which is not below y, so A returns no row
--   and B returns the row; so it is on (1, '-Infinity', 'Infinity')
create table "t" ("id" INTEGER PRIMARY KEY, "x" NUMERIC, "y" NUMERIC);
SELECT "id" FROM "t" WHERE "x" < 0 AND "y" > 0 AND (SELECT SUM(v) FROM (SELECT "x" AS v UNION ALL SELECT "y") u) < "y";
SELECT "id" FROM "t" WHERE "x" < 0 AND "y" > 0;
