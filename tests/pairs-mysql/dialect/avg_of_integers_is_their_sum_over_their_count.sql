-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: MySQL computes AVG(x) as SUM(x) / COUNT(x), to the last digit it keeps, and shows the
--   quotient of a sum of integers to four places: both sides return (1, 1.5000) over
--   staff = {(1, NULL, 1, NULL, NULL), (2, NULL, 1, NULL, NULL)}. PostgreSQL divides a bigint sum
--   by a bigint count as integers, and read that way the pair is not equivalent: A returns 1.5
--   there and B returns 1
-- argument: the frontend writes AVG(id) as SUM(id) / COUNT(id), MySQL's quotient, a function the
--   provers read as nothing more, so the two sides are one plan

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT team, AVG(id) AS v FROM staff GROUP BY team;
SELECT team, SUM(id) / COUNT(id) AS v FROM staff GROUP BY team;
