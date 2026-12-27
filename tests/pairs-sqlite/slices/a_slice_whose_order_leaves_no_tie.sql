-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- origin: a slice is read where no tie can change the rows it keeps: here the order ends in a
--   key of each table of the join, so no two rows tie. The two queries end in it alike, and it
--   is dropped from both as in every dialect: the pair is the join written both ways round
-- argument: the two joins are the same rows, no two of them tie in the order, and so its first
--   row is one row however SQLite reads them

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT s.name FROM staff AS s JOIN team AS t ON s.name = t.title ORDER BY s.pay DESC, s.id, t.id LIMIT 1;
SELECT s.name FROM team AS t JOIN staff AS s ON s.name = t.title ORDER BY s.pay DESC, s.id, t.id LIMIT 1;
