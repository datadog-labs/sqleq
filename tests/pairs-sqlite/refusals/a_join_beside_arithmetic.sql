-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: SQLite ranks || above *, and the parser beside it: 2 * 3 || 4 is 2 * 34 to SQLite and 64
--   to PostgreSQL. Beside arithmetic, one of the two is read in parentheses only
-- argument: the join of 3 and 4 is '34', which SQLite reads as 34 under the product

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id FROM staff WHERE pay = 2 * 3 || 4;
SELECT id FROM staff WHERE pay = 68;
