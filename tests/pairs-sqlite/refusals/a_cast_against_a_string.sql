-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: a CAST has the affinity of its type, so SQLite reads the string beside it as a
--   number; the dialect does not follow the affinity of a CAST, of MIN and MAX or of a column of
--   a set operation
-- argument: beside the cast '1' is the number 1, and = holds the same in either order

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
SELECT id FROM staff WHERE CAST(pay AS REAL) = '1';
SELECT id FROM staff WHERE '1' = CAST(pay AS REAL);
