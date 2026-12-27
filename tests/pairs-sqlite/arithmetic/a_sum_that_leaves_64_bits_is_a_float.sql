-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- origin: past 64 bits SQLite's + is a float, and what is taken from it again is taken from the
--   float. To PostgreSQL the sum is an error there, and the two queries are equal wherever both
--   run; the plan names the operation as SQLite's own and proves nothing of it
-- witness: staff = {(1, NULL, 9223372036854775807, 1, NULL, NULL)}: A returns 0.0, the float of
--   the sum less the float of team, and B returns 1

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT pay + team - team FROM staff;
SELECT pay FROM staff;
