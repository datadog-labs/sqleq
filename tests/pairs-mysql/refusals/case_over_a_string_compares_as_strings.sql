-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: a simple CASE compares each WHEN with its operand as the operand says: over a string, as
--   strings, and a date and a time in a WHEN as its text, '2024-01-05 00:00:00', which is not
--   '2024-01-05'. Compared as = compares them, the string is that midnight and the pair is
--   equivalent
-- witness: staff = {(1, NULL, NULL, NULL, NULL)}: A returns nothing, B returns 1

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE CASE '2024-01-05' WHEN TIMESTAMP '2024-01-05 00:00:00' THEN 1 ELSE 0 END = 1;
SELECT id FROM staff;
