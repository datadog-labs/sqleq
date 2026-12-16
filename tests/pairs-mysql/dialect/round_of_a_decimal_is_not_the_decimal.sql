-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- origin: `ROUND` of a DECIMAL is exact, half away from zero, and a function of its own in the
--   plan, which no prover takes for the number it rounds
-- witness: staff = {(1, NULL, NULL, 0.50, NULL)}: A returns (1, 1), and B (1, 0.50)

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, ROUND(pay) AS r FROM staff;
SELECT id, pay AS r FROM staff;
