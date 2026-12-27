-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- origin: a UNIQUE column that does not say NOT NULL is a key of the rows that hold a value
--   there, and the equality of WHERE leaves no other row. The frontend reads the column by
--   that; no prover is told of a key that may hold NULL, so the pair stays unproved
-- argument: at most one row has the code 'abc', so its group is that row

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE,
  code TEXT UNIQUE
);
SELECT code, name FROM staff WHERE code = 'abc' GROUP BY code;
SELECT code, name FROM staff WHERE code = 'abc';
