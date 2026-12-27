-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: a column declared DATE has the affinity NUMERIC: SQLite holds a string that reads as
--   a number against it as the number. Not read yet
-- argument: '2020-01-01' does not read as a number, so the three comparisons are of strings,
--   and = is >= and <=

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id FROM staff WHERE joined = '2020-01-01';
SELECT id FROM staff WHERE joined >= '2020-01-01' AND joined <= '2020-01-01';
