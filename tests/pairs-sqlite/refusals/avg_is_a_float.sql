-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: SQLite's AVG is a float, and its / of two integers an integer; neither is read yet
-- witness: staff = {(1, NULL, NULL, 1, NULL, NULL), (2, NULL, NULL, 2, NULL, NULL)}: A returns
--   1.5, B returns 1

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT AVG(pay) FROM staff;
SELECT SUM(pay) / COUNT(pay) FROM staff;
