-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: SQLite names a column that a derived table computes with no alias after its text as
--   written, and a name in quotes spells it: "id - 0" in A's inner WHERE is the column of d, and
--   not the column of that name tally has, which B names. To PostgreSQL the column of d has no
--   name to spell, and the two are one query, which is how the frontend read them (#501)
-- witness: tally = {(1, 1)}, team = {(2, 'a', NULL, NULL)}: A returns no row, since no team has
--   the id 1, and B returns 1

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE tally (k INTEGER PRIMARY KEY, "id - 0" INTEGER);
SELECT k FROM tally WHERE EXISTS (SELECT 1 FROM (SELECT id - 0 FROM team) AS d WHERE "id - 0" = 1);
SELECT k FROM tally WHERE EXISTS (SELECT 1 FROM (SELECT id - 0 AS x FROM team) AS d WHERE tally."id - 0" = 1);
