-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- origin: the shared subset: a subquery used as a value, where it is an aggregate over all its
--   rows
-- argument: the subquery returns one row, so = with it and IN over it are one test, NULL in
--   both when no pay is known

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id FROM staff WHERE pay = (SELECT MAX(pay) FROM staff);
SELECT id FROM staff WHERE pay IN (SELECT MAX(pay) FROM staff);
