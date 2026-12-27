-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: SQLite takes the first row of a subquery used as a value, where PostgreSQL raises an
--   error on a second
-- argument: every row of the subquery is 1, so its first is 1 where staff has a row, and NULL
--   where it has none

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id FROM team WHERE id = (SELECT 1 FROM staff);
SELECT id FROM team WHERE id = 1 AND EXISTS (SELECT 1 FROM staff);
