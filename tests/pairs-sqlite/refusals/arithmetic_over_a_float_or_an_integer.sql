-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: a COALESCE over a float and an integer written out returns either as it is, and SQLite
--   computes with the one it is; the plan would compute with a float in both. Not read
-- argument: 0 * 2 is 0, and the product is NULL only where rate is

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT COALESCE(rate, 0) * 2 FROM staff;
SELECT COALESCE(rate * 2, 0) FROM staff;
