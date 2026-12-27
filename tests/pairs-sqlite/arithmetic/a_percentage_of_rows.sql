-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: the percentage SQLite text writes: a sum of conditions made a float by a cast or by a
--   float beside it, times 100, over a count
-- argument: the float of the sum times 100.0 over the float of the count, in both: an integer
--   written out beside a float is the float of it

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT CAST(SUM(pay > 1) AS REAL) * 100 / COUNT(*) FROM staff;
SELECT SUM(pay > 1) * 100.0 / COUNT(*) FROM staff;
