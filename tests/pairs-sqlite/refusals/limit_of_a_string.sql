-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample-unordered
-- expect sqleq-solver: no-plan
-- origin: SQLite takes a string after LIMIT for the number it reads as, and a float for the
--   count where it is whole; the dialect reads a count written out in digits and nothing else
-- argument: '2' reads as 2

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id FROM staff ORDER BY id LIMIT '2';
SELECT id FROM staff ORDER BY id LIMIT 2;
