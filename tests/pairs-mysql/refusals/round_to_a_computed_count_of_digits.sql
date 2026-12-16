-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL takes any value for the digits `ROUND` keeps: an expression, a string, a decimal it
--   rounds, a column. The dialect reads a whole number written out, and refuses the rest by name
-- argument: `1 + 1` is 2

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, ROUND(id / team, 1 + 1) AS r FROM staff;
SELECT id, ROUND(id / team, 2) AS r FROM staff;
