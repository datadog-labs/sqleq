-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: unsupported
-- origin: PostgreSQL's ascending order puts a NULL last, under which the two are one slice;
--   SQLite's puts it first
-- witness: staff = {(1, NULL, NULL, NULL, NULL, NULL), (2, NULL, NULL, 5, NULL, NULL)}: A
--   returns NULL, B returns 5

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT pay FROM staff ORDER BY pay LIMIT 1;
SELECT pay FROM staff ORDER BY pay NULLS LAST LIMIT 1;
