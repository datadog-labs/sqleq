-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample-unordered
-- expect sqleq-solver: no-plan
-- origin: of the rows that tie at a LIMIT SQLite keeps the ones it reads first, and it reads a
--   join in the order the tables are written where nothing else decides: the same join written
--   the other way round keeps another row. The dialect reads no slice a tie can change, here
--   the one the two queries end in alike, which every dialect drops from both; the fuzz axis
--   takes no difference from the rows a tie chose
-- witness: team = {(1, 'bob', NULL, NULL), (2, 'ann', NULL, NULL)}, staff = {(1, 'ann', NULL, 5,
--   NULL, NULL), (2, 'bob', NULL, 5, NULL, NULL)}: the two tie on their pay, A returns ann and B
--   returns bob

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT s.name FROM staff AS s JOIN team AS t ON s.name = t.title ORDER BY s.pay DESC LIMIT 1;
SELECT s.name FROM team AS t JOIN staff AS s ON s.name = t.title ORDER BY s.pay DESC LIMIT 1;
