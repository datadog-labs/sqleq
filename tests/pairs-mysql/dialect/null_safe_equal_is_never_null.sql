-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- origin: MySQL's null-safe `<=>` is 0 where one side is NULL, and `=` is NULL there: under NOT the
--   first keeps the row and the second drops it. The pair must not be proved
-- witness: staff = {(1, 'ann', NULL, NULL, NULL)}: A returns the row, and B none

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE NOT team <=> 1;
SELECT id FROM staff WHERE NOT team = 1;
