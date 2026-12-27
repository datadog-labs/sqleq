-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- origin: the year STRFTIME writes is a string, above every number; its cast is the integer it
--   spells. PostgreSQL would compare two numbers in both
-- witness: staff = {(1, NULL, NULL, NULL, NULL, '2000-01-01', NULL)}: A returns the row and B
--   nothing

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
SELECT id FROM staff WHERE CAST(STRFTIME('%Y', joined) AS INTEGER) > 2010;
