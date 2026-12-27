-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: STRFTIME('%s', x) writes digits alone, but under `subsec` it writes the seconds with
--   their fraction, a float to arithmetic; a time value or a modifier that is a column may hold
--   that word, so the string is not read as its integer
-- witness: staff = {(1, 'subsec', NULL, NULL, NULL, NULL, '2014-03-05 10:11:13')}: A returns
--   (1, 199144896.142...) and B (1, 199144896)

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
SELECT id, STRFTIME('%s', seen, name) / 7 FROM staff WHERE name = 'subsec';
SELECT id, CAST(STRFTIME('%s', seen, name) AS INTEGER) / 7 FROM staff WHERE name = 'subsec';
