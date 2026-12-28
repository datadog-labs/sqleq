-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: a member of an IN list is held against the value before IN without the affinity of a
--   column, and the plan's IN does not say which members were columns. So no comparison of two
--   kinds is read in a pair with a list of values that are not written out
-- argument: '1' is the number 1 beside pay, and team IN (pay, 2) compares integers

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
SELECT id FROM staff WHERE pay = '1' AND team IN (pay, 2);
SELECT id FROM staff WHERE pay = 1 AND (team = pay OR team = 2);
