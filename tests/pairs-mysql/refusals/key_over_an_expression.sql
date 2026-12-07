-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: a key over an expression is a key of no column, and says nothing of the rows. It
--   changes how MySQL reads that expression in a query all the same: off the key, as a stored
--   DATETIME, with the constant it is compared with rounded to the key's digits first. So
--   `00:00:00.5` is looked up as `00:00:01`. To the plan the CASE is a value the query computes,
--   which is in no key. The dialect refuses a table with a key over anything but its columns
-- witness: visit = {(1, NULL, 2020-01-01 00:00:01)}: A returns 1, B returns nothing

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
CREATE TABLE visit (
  id INT PRIMARY KEY,
  staff INT,
  seen DATETIME,
  KEY shown ((CASE WHEN id > 0 THEN seen ELSE seen END))
);
SELECT id FROM visit WHERE CASE WHEN id > 0 THEN seen ELSE seen END = TIMESTAMP '2020-01-01 00:00:00.5';
SELECT id FROM visit WHERE CASE WHEN id > 0 THEN seen ELSE seen END >= TIMESTAMP '2020-01-01 00:00:00.5' AND CASE WHEN id > 0 THEN seen ELSE seen END <= TIMESTAMP '2020-01-01 00:00:00.5';
