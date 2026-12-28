-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- origin: CAST(x AS INTEGER) cuts a float towards zero, and ROUND goes to the nearest whole
--   number, away from zero at a half
-- witness: staff = {(1, NULL, NULL, NULL, 2.5, NULL)}: A returns 2 and B returns 3.0

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT CAST(rate AS INTEGER) FROM staff;
SELECT ROUND(rate) FROM staff;
