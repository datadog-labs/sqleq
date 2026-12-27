-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: to SQLite a comparison is the integer 1 or 0, or NULL; PostgreSQL has a boolean. The
--   plan states the CASE it is
-- argument: the comparison is 1 where it holds, 0 where it does not, and NULL where pay is NULL

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT pay > 1 FROM staff;
SELECT CASE WHEN pay > 1 THEN 1 WHEN pay <= 1 THEN 0 END FROM staff;
