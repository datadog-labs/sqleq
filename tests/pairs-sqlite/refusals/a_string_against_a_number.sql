-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: SQLite compares a string and a number as two classes, the number below; PostgreSQL
--   reads the string as a number. With no column on either side SQLite converts neither, and
--   the dialect does not read a comparison of two kinds that are both written out
-- witness: staff = {(1, NULL, NULL, NULL, NULL, NULL)}: '1' = 1 is false, so A returns nothing,
--   and B the row

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id FROM staff WHERE '1' = 1;
SELECT id FROM staff;
