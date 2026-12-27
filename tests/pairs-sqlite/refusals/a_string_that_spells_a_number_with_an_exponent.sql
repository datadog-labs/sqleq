-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: a string that spells a number with an exponent is that number beside a column of
--   numbers; the dialect reads digits with at most one point, in as many digits as it reads a
--   number written out
-- argument: '1e1' is the number 10 beside pay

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
SELECT id FROM staff WHERE pay = '1e1';
SELECT id FROM staff WHERE pay = 10;
