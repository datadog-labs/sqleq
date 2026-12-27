-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: STRFTIME('%J', x) writes the day with its fraction, and without one at noon: to
--   arithmetic an integer or a float by the value, which the plan has no one reading for
-- argument: the integer and the float are one number to `=`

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
SELECT id, STRFTIME('%J', seen) + 0 FROM staff;
SELECT id, CAST(STRFTIME('%J', seen) AS REAL) FROM staff;
