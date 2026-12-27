-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: a select item that is a name in double quotes naming nothing is the string, and SQLite
--   calls its column by the name's text: the same name outside the derived table is that column,
--   NULL on the rows the LEFT JOIN fills in, and no string

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT s.id FROM staff s LEFT JOIN (SELECT "none", id FROM team) t ON t.id = s.team WHERE "none" IS NULL;
SELECT s.id FROM staff s LEFT JOIN (SELECT 'none' AS word, id FROM team) t ON t.id = s.team WHERE 'none' IS NULL;
