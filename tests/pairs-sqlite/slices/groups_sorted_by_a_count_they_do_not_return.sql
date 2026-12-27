-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample-unordered
-- expect sqleq-solver: proved-unordered
-- origin: a slice of groups sorted by an aggregate that is no select item, which SQLite
--   computes beside the list: lowered as the query with the aggregate in its list, sliced,
--   and the list cut back
-- argument: both sort the groups by their size and then their team, which leaves no tie, and
--   return the team of the first; one row has one order

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT team FROM staff GROUP BY team ORDER BY COUNT(*) DESC, team LIMIT 1;
SELECT d.team FROM (SELECT team, COUNT(*) AS c FROM staff GROUP BY team) AS d ORDER BY d.c DESC, d.team LIMIT 1;
