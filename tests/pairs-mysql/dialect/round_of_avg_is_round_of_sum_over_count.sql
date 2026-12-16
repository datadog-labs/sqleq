-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: MySQL rounds a quotient written in ROUND off the digits it keeps, and `AVG(x)` is `SUM(x)
--   / COUNT(x)` to it to the last of them, so `ROUND(AVG(x), n)` is `ROUND(SUM(x) / COUNT(x), n)`:
--   one function of the sum and the count, with no quotient in the plan
-- argument: both sides round, to two digits, the sum of the ids of each team over their count; id
--   is never NULL

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT team, ROUND(AVG(id), 2) AS r FROM staff GROUP BY team;
SELECT team, ROUND(SUM(id) / COUNT(id), 2) AS r FROM staff GROUP BY team;
