-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: not-comparable
-- expect sqleq-solver: no-plan
-- origin: the word `now` reaches a date function through a derived table as well as written
--   among its arguments: the dialect refuses a query that calls a date function and writes the
--   word anywhere
-- argument: at one moment the two are one string, by date_is_strftime_under_its_format

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE,
  seen DATETIME
);
SELECT id, DATE(v.w) FROM staff, (SELECT 'now' AS w) AS v;
SELECT id, STRFTIME('%Y-%m-%d', v.w) FROM staff, (SELECT 'now' AS w) AS v;
