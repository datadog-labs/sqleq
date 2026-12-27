-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: SQLite groups a comma with the joins beside it, from the left: the ON of a join after it
--   reads the table before it, which to PostgreSQL is out of reach there
-- argument: the comma is a cross join of the first two, and the LEFT JOIN is of their rows

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT s.id, t.title FROM staff s, staff b LEFT JOIN team t ON s.team = t.id;
SELECT s.id, t.title FROM staff s CROSS JOIN staff b LEFT JOIN team t ON s.team = t.id;
