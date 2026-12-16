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
-- origin: issue #315: the rows of a set-returning function are read as an array only where the subquery
--   has no FROM. With one, the function runs once for each of its rows, and read as a value it would
--   be one row for each
-- witness: t = {(1, 'b')}, u = {(1, '{a,b}')}: A returns 1 and B nothing
create table "t" ("id" INTEGER PRIMARY KEY, "name" TEXT);
create table "u" ("id" INTEGER PRIMARY KEY, "tags" TEXT[]);
SELECT id FROM t WHERE name IN (SELECT unnest(tags) FROM u);
SELECT id FROM t WHERE name IN (SELECT tags[1] FROM u);
