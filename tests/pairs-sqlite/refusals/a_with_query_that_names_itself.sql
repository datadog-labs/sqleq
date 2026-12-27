-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: to SQLite a WITH query that names itself is a recursive one, with the word RECURSIVE
--   or without it; to PostgreSQL the name is the table's, and the two sides are one query
-- witness: staff = {(2, NULL, NULL, NULL, NULL, NULL)}: A returns 1, and B returns 1 and 2

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
WITH staff AS (SELECT 1 AS id UNION SELECT id FROM staff) SELECT id FROM staff;
SELECT 1 AS id UNION SELECT id FROM staff;
