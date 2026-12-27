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
-- origin: the year of a time value is NULL of a string that is none, where the first four
--   characters of the string are a string
-- witness: staff = {(1, 'abcde', NULL, NULL, NULL, NULL, NULL)}: A returns (1, NULL) and B (1, 'abcd')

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
SELECT id, STRFTIME('%Y', name) FROM staff;
SELECT id, SUBSTR(name, 1, 4) FROM staff;
