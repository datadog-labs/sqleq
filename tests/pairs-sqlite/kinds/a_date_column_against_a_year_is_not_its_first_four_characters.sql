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
-- origin: a year written as a string is a number beside a column declared a date, below every
--   date; beside the first four characters of the date, a string with no affinity, it stays a
--   string
-- witness: staff = {(1, NULL, NULL, NULL, NULL, '2019-05-05', NULL)}: A returns the row and B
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
SELECT id FROM staff WHERE joined >= '2020';
SELECT id FROM staff WHERE SUBSTR(joined, 1, 4) >= '2020';
