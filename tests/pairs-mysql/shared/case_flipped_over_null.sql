-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- origin: a control for the MySQL dialect: a CASE with its condition negated and its branches swapped
--   differs where the condition is unknown, in MySQL as in PostgreSQL
-- witness: staff = {(1, 'ann', NULL, NULL, NULL)}: pay is NULL, so A returns 'low' and B 'high'

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, CASE WHEN pay > 100 THEN 'high' ELSE 'low' END AS band FROM staff;
SELECT id, CASE WHEN pay <= 100 THEN 'low' ELSE 'high' END AS band FROM staff;
