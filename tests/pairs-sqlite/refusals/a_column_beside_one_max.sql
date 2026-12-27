-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: beside one MIN or MAX, SQLite returns a column outside GROUP BY from a row that holds
--   the extremum. The plan has no such operator, and where several rows hold it, which of them
--   is SQLite's choice: not read
-- argument: id is the row id, so one row holds the greatest, the first of the rows sorted
--   from the greatest down; over no row both sides return (NULL, NULL)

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
SELECT name, MAX(id) FROM staff;
SELECT (SELECT name FROM staff ORDER BY id DESC LIMIT 1), MAX(id) FROM staff;
