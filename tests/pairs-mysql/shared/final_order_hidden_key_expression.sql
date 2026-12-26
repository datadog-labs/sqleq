-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample-unordered
-- expect sqleq-solver: proved-unordered
-- origin: issue #474: both sides sort by an expression neither returns. In MySQL only a key
--   that is a column is put into the plan, so this pair's order is not compared
-- argument: WHERE true keeps every row, and both sides sort by staff.pay + 1

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, name FROM staff ORDER BY pay + 1;
SELECT id, name FROM staff WHERE true ORDER BY pay + 1;
