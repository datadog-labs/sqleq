-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: a select that aggregates with no GROUP BY has one group, of all its rows. A column
--   WHERE holds to one value is read as its MIN: that value, and NULL where there is no row
-- argument: the least of rows that all hold 'ann' is 'ann', and of no row SQLite returns NULL
--   for the column as MIN does

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE,
  code TEXT UNIQUE
);
SELECT name, COUNT(*) FROM staff WHERE name = 'ann';
SELECT MIN(name), COUNT(*) FROM staff WHERE name = 'ann';
