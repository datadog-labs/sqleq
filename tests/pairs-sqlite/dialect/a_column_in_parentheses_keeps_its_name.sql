-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- origin: a column in parentheses is the column, and a derived table's column of it has its
--   name: the id in A's inner WHERE is the id of d, and not that of the staff around, which B
--   names. Read as an item with no name, (id) left the name to the query around, and the two
--   were one plan (#501)
-- witness: team = {(2, 'a', NULL, NULL)}, staff = {(1, NULL, NULL, NULL, NULL, NULL)}: A returns
--   no row, since no team has the id 1, and B returns 1

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id FROM staff WHERE EXISTS (SELECT 1 FROM (SELECT (id) FROM team) AS d WHERE id = 1);
SELECT id FROM staff WHERE EXISTS (SELECT 1 FROM (SELECT id AS x FROM team) AS d WHERE staff.id = 1);
