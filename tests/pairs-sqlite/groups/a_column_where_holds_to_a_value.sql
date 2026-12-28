-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- origin: SQLite returns a column outside GROUP BY from some row of the group, where PostgreSQL
--   rejects the query. An equality of WHERE with a value written out makes it one value
-- argument: every row the filter keeps has the pay 5, so some row's pay is 5

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE,
  code TEXT UNIQUE
);
SELECT team, pay FROM staff WHERE pay = 5 GROUP BY team;
SELECT DISTINCT team, 5 FROM staff WHERE pay = 5;
