-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: a COALESCE over an integer and a string is one or the other to SQLite, row by row,
--   and has no affinity; PostgreSQL reads the string as an integer
-- witness: staff = {(1, NULL, NULL, NULL, NULL, NULL)}: COALESCE(pay, '0') is the string '0',
--   which is not the number 0, so A returns nothing, and B the row

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id FROM staff WHERE COALESCE(pay, '0') = 0;
SELECT id FROM staff WHERE pay = 0 OR pay IS NULL;
