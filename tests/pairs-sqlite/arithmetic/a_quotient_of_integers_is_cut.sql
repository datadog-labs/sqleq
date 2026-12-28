-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- origin: SQLite's / of two integers is the integer towards zero, and of a float and an integer
--   the quotient of two floats; the two are two operations in the plan
-- witness: staff = {(1, NULL, NULL, 1, NULL, NULL)}: A returns 0 and B returns 0.5

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT pay / 2 FROM staff;
SELECT CAST(pay AS REAL) / 2 FROM staff;
