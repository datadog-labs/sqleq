-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: SQLite's IIF is a CASE: a WHEN for each pair of a condition and a value, and an ELSE
--   where a value is left over
-- argument: IIF returns the value after the first condition that holds, the value left over where
--   none does, and NULL where none is left over

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT IIF(pay > 3, 'a', pay > 1, 'b', 'c'), IIF(team = 1, name) FROM staff;
SELECT CASE WHEN pay > 3 THEN 'a' WHEN pay > 1 THEN 'b' ELSE 'c' END, CASE WHEN team = 1 THEN name END FROM staff;
