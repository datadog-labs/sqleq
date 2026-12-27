-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: the first row of a column sorted downwards, where a NULL is last, is lowered as
--   the MAX it is
-- argument: a descending order puts every NULL after the values, so its first row is the
--   greatest value, and NULL where there is none: what MAX says

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id, (SELECT pay FROM staff ORDER BY pay DESC LIMIT 1) FROM team;
SELECT id, (SELECT MAX(pay) FROM staff) FROM team;
