-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: SQLite returns a column outside GROUP BY from some row of the group, where PostgreSQL
--   rejects the query. Where the rows of a group differ in it, which row is SQLite's choice, and
--   the dialect reads the column only where the keys make it one value; the fuzz axis takes no
--   difference from a row SQLite chose
-- witness: staff = {(1, 'ann', 1, NULL, NULL, NULL, NULL), (2, 'bob', 1, NULL, NULL, NULL, NULL)}:
--   A returns (1, 'ann') and B returns (1, 'bob')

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
SELECT team, name FROM staff GROUP BY team;
SELECT team, MAX(name) FROM staff GROUP BY team;
