-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: SQLite looks a name of an ON up in the whole FROM, the tables after the join among
--   them, and only then in the queries around: pay in the first ON is the pay of c, and in the
--   second, which says so, that of the staff the subquery is run for. Read over the tables up
--   to its join and then the query around, the two are one plan (#500)
-- witness: team = {(1, 'a', NULL, NULL)}, staff = {(1, NULL, NULL, 1, NULL, NULL), (2, NULL,
--   NULL, 5, NULL, NULL)}: A returns (1, 1), (2, 1) and B returns (1, 1), (2, 0)

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id, (SELECT COUNT(*) FROM team a JOIN team b ON b.id = pay JOIN staff c ON c.id = 1) FROM staff;
SELECT id, (SELECT COUNT(*) FROM team a JOIN team b ON b.id = staff.pay JOIN staff c ON c.id = 1) FROM staff;
