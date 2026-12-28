-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: SQLite holds two rows apart by a UNIQUE key only where neither has a NULL in it, so
--   the rows with no code are one group of several rows, and a column of it is some row's
-- witness: staff = {(1, 'ann', NULL, NULL, NULL, NULL, NULL), (2, 'bob', NULL, NULL, NULL, NULL,
--   NULL)}: A returns one row and B returns two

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
SELECT code, name FROM staff GROUP BY code;
SELECT code, name FROM staff;
