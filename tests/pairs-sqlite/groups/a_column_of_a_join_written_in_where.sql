-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- origin: an equality that is a conjunct of WHERE holds of every row grouped, as one of an
--   inner join's ON does
-- argument: each group is the staff of one team, more than one of them, and the team is in the
--   result of B once, for that count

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
SELECT t.title FROM staff AS s, team AS t WHERE s.team = t.id GROUP BY s.team HAVING COUNT(*) > 1;
SELECT t.title FROM team AS t WHERE (SELECT COUNT(*) FROM staff AS s WHERE s.team = t.id) > 1;
