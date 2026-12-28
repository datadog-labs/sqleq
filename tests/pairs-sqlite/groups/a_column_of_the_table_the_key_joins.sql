-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- origin: a column outside GROUP BY is read where the keys make it one value in each group: the
--   ON of the join holds s.team equal to the row id of the team in every row that is grouped
-- argument: a group of s.team is the staff of one team, and the group of that team's id is the
--   same rows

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
SELECT t.title, COUNT(*) FROM staff AS s JOIN team AS t ON s.team = t.id GROUP BY s.team;
SELECT t.title, COUNT(*) FROM staff AS s JOIN team AS t ON s.team = t.id GROUP BY t.id;
