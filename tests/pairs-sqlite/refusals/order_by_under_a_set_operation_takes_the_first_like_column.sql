-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent-unordered
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample-unordered
-- expect sqleq-solver: no-plan
-- origin: under a set operation SQLite sorts by the first select item that is the column an
--   ORDER BY names, here the first, under its alias x; PostgreSQL sorts by the item of that
--   name, the second
-- witness: staff = {(1, NULL, 9, 5, NULL, NULL), (2, NULL, 8, 7, NULL, NULL)}: the rows are
--   (1, 1), (2, 2), (5, 9), (7, 8); A returns them in that order, by their first column, and B
--   returns (7, 8) before (5, 9)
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
SELECT id AS x, id FROM staff UNION SELECT pay, team FROM staff ORDER BY id;
SELECT id AS x, id FROM staff UNION SELECT pay, team FROM staff ORDER BY 2;
