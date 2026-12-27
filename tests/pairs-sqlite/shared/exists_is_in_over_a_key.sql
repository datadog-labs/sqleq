-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- origin: the shared subset: EXISTS with a correlated equality, and IN over a subquery
-- argument: both keep a row of staff whose team is the id of some team, and neither keeps one
--   whose team is NULL

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT s.id FROM staff s WHERE EXISTS (SELECT 1 FROM team t WHERE t.id = s.team);
SELECT s.id FROM staff s WHERE s.team IN (SELECT id FROM team);
