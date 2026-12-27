-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent-unordered
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample-unordered
-- expect sqleq-solver: no-plan
-- origin: under a set operation SQLite looks an ORDER BY name up in each query in turn: id is
--   two tables' in the first, so it is the second query's second column. PostgreSQL reads the
--   first column, named id
-- witness: staff = {(1, NULL, 1, 5, NULL, NULL), (2, NULL, 1, 3, NULL, NULL)}, team = {(1,
--   'ops', NULL, NULL)}: the rows are (1, 5), (2, 3), (5, 1), (3, 2); A sorts them by their
--   second column and B by their first
-- argument: the two differ in their ORDER BY alone, which changes no row

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT s.id, s.pay FROM staff s JOIN team t ON s.team = t.id UNION SELECT pay, id FROM staff ORDER BY id;
SELECT s.id, s.pay FROM staff s JOIN team t ON s.team = t.id UNION SELECT pay, id FROM staff ORDER BY 1;
