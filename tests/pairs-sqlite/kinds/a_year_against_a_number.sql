-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- origin: STRFTIME('%Y', x) > 2010 compares a string with a number, neither a column, so SQLite
--   converts nothing, and to it every string is above every number: the comparison holds
--   wherever the year is not NULL. PostgreSQL would compare two numbers
-- argument: a string sorts after a number, so the condition is true of every year and NULL of
--   none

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
SELECT id FROM staff WHERE STRFTIME('%Y', joined) > 2010;
SELECT id FROM staff WHERE STRFTIME('%Y', joined) IS NOT NULL;
