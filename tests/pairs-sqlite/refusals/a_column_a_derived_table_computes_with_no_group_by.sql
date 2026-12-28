-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: with no GROUP BY, a column of a table in FROM is NULL where there is no row, and a
--   column a query in FROM computes is the expression behind it: 7 AS x is 7 there, and its MIN
--   is NULL. So the column is read as its MIN only where it is a table's. The fuzzer compares
--   the number of rows alone where a side has such a column, and finds nothing here
-- witness: staff = {}: A returns (7, 0) and B returns (NULL, 0)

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
SELECT x, COUNT(*) FROM (SELECT 7 AS x FROM staff) AS d WHERE x = 7;
SELECT MIN(x), COUNT(*) FROM (SELECT 7 AS x FROM staff) AS d WHERE x = 7;
