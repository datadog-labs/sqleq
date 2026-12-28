-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: a cast to REAL has the affinity of a float whatever it is of, and of a float the plan
--   holds the float in the cast's place. A column of a derived table that does not take its
--   value from a column of a table has no affinity, so beside the cast SQLite reads '2.5' as a
--   number and beside the column as a string. An independent review found the two queries in
--   one plan; a pair that holds such a cast now has no comparison of two kinds settled
-- witness: staff = {(1, NULL, NULL, NULL, NULL, NULL, NULL)}: A holds 2.5 against the number
--   2.5 and returns the row, B holds it against a string and returns nothing

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE,
  seen DATETIME
);
SELECT s.id FROM (SELECT id, 2.5 AS part FROM staff) AS s WHERE CAST(s.part AS REAL) = '2.5';
SELECT s.id FROM (SELECT id, 2.5 AS part FROM staff) AS s WHERE s.part = '2.5';
