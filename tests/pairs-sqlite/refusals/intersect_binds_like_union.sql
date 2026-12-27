-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: SQLite groups a chain of set operations from the left, INTERSECT included; PostgreSQL
--   and the parser bind INTERSECT first
-- witness: staff = {(1, 'ann', NULL, NULL, NULL, NULL)}, team = {}: A is the names and titles
--   that are titles, none, and B returns 'ann'

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT name FROM staff UNION SELECT title FROM team INTERSECT SELECT title FROM team;
SELECT name FROM staff UNION SELECT title FROM team;
