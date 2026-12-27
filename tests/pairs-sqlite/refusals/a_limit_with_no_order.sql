-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: a LIMIT with no ORDER BY keeps the rows SQLite reads first, whichever they are: every
--   row ties with every other, and the same join written the other way round keeps another
--   row. The dialect reads no slice a tie can change
-- witness: team = {(1, 'bob', NULL, NULL), (2, 'ann', NULL, NULL)}, staff = {(1, 'ann', NULL, 5,
--   NULL, NULL), (2, 'bob', NULL, 5, NULL, NULL)}: A returns ann and B returns bob

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT s.name FROM staff AS s JOIN team AS t ON s.name = t.title LIMIT 1;
SELECT s.name FROM team AS t JOIN staff AS s ON s.name = t.title LIMIT 1;
