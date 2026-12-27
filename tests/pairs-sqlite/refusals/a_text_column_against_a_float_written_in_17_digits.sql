-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: a string column gives the float beside it the affinity TEXT, and SQLite 3.55 writes
--   17 digits of some floats below 0.001 whose shortest spelling is far shorter. The dialect
--   reads the text of a float from 0.001 up, written in at most 12 digits
-- argument: SQLite writes the float 0.000986 as 0.0009859999999999999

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
SELECT id FROM staff WHERE name = 0.000986;
SELECT id FROM staff WHERE name = '0.0009859999999999999';
