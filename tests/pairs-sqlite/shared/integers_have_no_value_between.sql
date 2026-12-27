-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- origin: the shared subset: comparisons of an integer column with integers written out
-- argument: pay is an integer or NULL in every row the dialect is about, and no integer is
--   between 0 and 1

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT team, SUM(pay) FROM staff WHERE pay > 0 GROUP BY team;
SELECT team, SUM(pay) FROM staff WHERE pay >= 1 GROUP BY team;
