-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: AVG of integers is read as the float of their sum over their count, which is what SQLite
--   computes wherever the sum is an integer of 64 bits; where it is not, SUM fails and no proof
--   speaks of that database
-- argument: the sum of the integers that are not NULL over their number, as floats; NULL of no
--   such integer, where the count is 0 and the quotient NULL

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT team, AVG(pay) FROM staff GROUP BY team;
SELECT team, CAST(SUM(pay) AS REAL) / COUNT(pay) FROM staff GROUP BY team;
