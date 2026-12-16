-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- origin: MySQL rounds half away from zero, and `DIV` cuts the quotient toward zero. Both are
--   functions of their own names in the plan
-- witness: staff = {(5, NULL, 2, NULL, NULL)}: A returns (5, 3), and B (5, 2)

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, ROUND(id / team) AS r FROM staff;
SELECT id, id DIV team AS r FROM staff;
