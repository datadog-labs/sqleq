-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: a dependence is read off an equality that holds of every row grouped, a conjunct of
--   WHERE or of an inner join's ON. The ON of an outer join does not hold of the rows it fills
--   with NULL, and what follows from it all the same is not read
-- argument: the staff of one team are joined to that team, or all of them to no row, so the
--   title is one value in each group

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
SELECT s.team, t.title FROM staff AS s LEFT JOIN team AS t ON s.team = t.id GROUP BY s.team;
SELECT DISTINCT s.team, t.title FROM staff AS s LEFT JOIN team AS t ON s.team = t.id;
