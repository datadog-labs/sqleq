-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: to SQLite every query of a WITH is in reach of every other, so the first names the
--   second and not the table team; PostgreSQL reads the table, and the two sides are one query
-- witness: team = {(1, 'ops', NULL, NULL)}, staff = {(2, NULL, NULL, 1, NULL, NULL)}: A returns
--   2, the id of the staff paid 1, and B returns 1

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
WITH a AS (SELECT id FROM team), team AS (SELECT id FROM staff WHERE pay = 1) SELECT id FROM a;
SELECT id FROM team;
