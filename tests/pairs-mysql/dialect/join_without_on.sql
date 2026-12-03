-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: to MySQL `JOIN` and `INNER JOIN` without `ON` are `CROSS JOIN`; PostgreSQL does not read the
--   spelling at all. The dialect reads it as the cross join
-- argument: MySQL reads `JOIN` without a condition as `CROSS JOIN`

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT s.id, t.id AS team FROM staff s JOIN team t;
SELECT s.id, t.id AS team FROM staff s CROSS JOIN team t;
