-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #322: regexp_matches returns a set, and the frontend's list of such functions did
--   not name it, so it was lowered as a scalar, one value for each row, and sqleq-solver proved
--   the pair
-- witness: t = {(1, 'a,b'), (2, 'x')}: nothing in 'x' matches, so A returns 1, and B 1 and 2
create table "t" ("id" INTEGER, "s" TEXT);
SELECT "id" FROM (SELECT "id", regexp_matches("s", 'a') AS "m" FROM "t") AS "x";
SELECT "id" FROM "t";
