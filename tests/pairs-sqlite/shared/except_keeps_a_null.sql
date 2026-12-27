-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- origin: the shared subset: EXCEPT, which compares a NULL as a value
-- witness: staff = {(1, NULL, NULL, NULL, NULL, NULL)}, team = {(1, 'ops', NULL, NULL)}: A
--   returns NULL, B nothing

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT name FROM staff EXCEPT SELECT title FROM team;
SELECT DISTINCT name FROM staff WHERE name NOT IN (SELECT title FROM team);
