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
-- origin: issue #420: the same with `ilike`: A's subquery is SELECT 'a' AS "ilike" FROM "t" to
--   Postgres, and was `'a' ILIKE from` over no table to the parser
-- witness: t = {}, u = {(1, 'a')}: the subquery has no row, so A returns nothing, and B the row
create table "t" ("a" INTEGER);
create table "u" ("k" INTEGER, "from" TEXT);
SELECT "k" FROM "u" WHERE EXISTS (SELECT 'a' ilike FROM "t");
SELECT "k" FROM "u";
