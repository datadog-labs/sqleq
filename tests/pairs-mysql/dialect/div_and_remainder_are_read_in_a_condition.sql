-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- origin: MySQL's `DIV` cuts the quotient toward zero to an integer and its `%` keeps the sign of
--   the dividend; both are exact, and NULL of a zero divisor, so they are read wherever a value is.
--   `MOD(a, b)` is `a % b` to MySQL
-- argument: id is the key of staff, so the row t of B's EXISTS is s itself

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, team DIV 2 AS h FROM staff WHERE team % 2 = 1;
SELECT s.id, s.team DIV 2 AS h FROM staff s WHERE EXISTS (SELECT 1 FROM staff t WHERE t.id = s.id AND MOD(t.team, 2) = 1);
