-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- origin: the column read off a group is the one the keys determine, the title of the team,
--   and no other string of the group
-- witness: team = {(1, 'a', NULL, NULL)}, staff = {(1, 'b', 1, NULL, NULL, NULL, NULL)}: A
--   returns (1, 'a') and B returns (1, 'b')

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
SELECT s.team, t.title FROM staff AS s JOIN team AS t ON s.team = t.id GROUP BY s.team;
SELECT s.team, MAX(s.name) FROM staff AS s JOIN team AS t ON s.team = t.id GROUP BY s.team;
