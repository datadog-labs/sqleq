-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: unsupported
-- origin: MySQL writes the derived table of A to a table of its own before it reads it, for the
--   `DISTINCT`. What it writes there is the rounded number, rounded off the digits MySQL keeps of
--   the quotient, as it is where B computes it: 1 / 22 is 0.045 on both sides, of 0.045454545,
--   though the quotient is shown as 0.0455. The pair of
--   refusals/round_of_a_quotient_read_through_a_column.sql rounds outside the derived table, and
--   differs
-- argument: id is the key of staff, so `DISTINCT` drops no row, and both sides return id and the
--   same rounded quotient

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT x.id, x.r FROM (SELECT DISTINCT id, ROUND(id / 22, 3) AS r FROM staff) x;
SELECT id, ROUND(id / 22, 3) AS r FROM staff;
