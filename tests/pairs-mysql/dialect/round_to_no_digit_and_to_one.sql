-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- origin: `ROUND` of a quotient to each number of digits is a function of its own name: what MySQL
--   rounds to a whole number it does not round to one digit past the point
-- witness: staff = {(1, NULL, 2, NULL, NULL)}: A returns (1, 1), and B (1, 0.5)

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, ROUND(id / team) AS r FROM staff;
SELECT id, ROUND(id / team, 1) AS r FROM staff;
