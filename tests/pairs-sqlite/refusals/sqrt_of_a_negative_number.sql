-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: SQRT, one of SQLite's mathematical functions (#600), which the dialect does not read:
--   of a negative number it is NULL to SQLite, and an error to PostgreSQL
-- argument: SQRT is NULL of NULL and of a number with no root, which are the negative ones, and
--   a float of every other

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id FROM staff WHERE SQRT(rate) IS NULL;
SELECT id FROM staff WHERE rate IS NULL OR rate < 0;
