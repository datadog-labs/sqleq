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
-- origin: a negative start counts from the end of the string in SQLite; PostgreSQL counts it from
--   before the string, and returns the whole of it. It is in the plan under a name of the
--   dialect's own
-- witness: staff = {(1, 'abc', NULL, NULL, NULL, NULL)}: A returns 'bc' and B 'abc'

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT SUBSTR(name, -2) FROM staff;
SELECT name FROM staff;
