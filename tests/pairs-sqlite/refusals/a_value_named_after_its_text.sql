-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:schema
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: SQLite names a select item with no alias after its text, and a query around can spell
--   that name in quotes; the lowering gives the item no name
-- argument: the derived table's one column is called max(pay)

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT "max(pay)" FROM (SELECT max(pay) FROM staff) AS m;
SELECT MAX(pay) FROM staff;
