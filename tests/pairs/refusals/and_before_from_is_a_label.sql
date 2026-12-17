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
-- origin: issue #420: `and` may be a bare column label, so Postgres reads A's subquery as SELECT
--   true AS "and" FROM "t". The parser read `true AND from`, a column of "u", with "t" for the
--   item's alias and no FROM, so the subquery always had a row and the pair was proved
-- witness: t = {}, u = {(1, true)}: the subquery has no row, so A returns nothing, and B the row
create table "t" ("a" INTEGER);
create table "u" ("k" INTEGER, "from" BOOLEAN);
SELECT "k" FROM "u" WHERE EXISTS (SELECT true and FROM "t");
SELECT "k" FROM "u";
