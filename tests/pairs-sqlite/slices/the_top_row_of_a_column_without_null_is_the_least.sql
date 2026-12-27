-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: a column declared NOT NULL has no NULL to put first, so the first row of its
--   ascending order is lowered as its MIN
-- argument: title is NULL in no row, so the first row of the order is the least title, and
--   NULL of an empty table: what MIN says

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id, (SELECT title FROM team ORDER BY title LIMIT 1) FROM staff;
SELECT id, (SELECT MIN(title) FROM team) FROM staff;
