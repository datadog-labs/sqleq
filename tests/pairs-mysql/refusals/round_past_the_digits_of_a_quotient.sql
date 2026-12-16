-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: past three digits `ROUND` of a quotient returns the quotient as MySQL shows it, to four:
--   `ROUND(1 / 8, 5)` is 0.1250. The dialect reads `ROUND` to a whole number of digits from 0 to 3,
--   written out
-- argument: MySQL shows a quotient rounded to four digits past the point, which is what A rounds it
--   to

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, ROUND(id / team, 4) AS r FROM staff;
SELECT id, id / team AS r FROM staff;
