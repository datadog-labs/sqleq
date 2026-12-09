-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL compares a string with a number as numbers, and reads a string that is not one as 0.
--   The dialect refuses a comparison across the two
-- witness: staff = {(1, 'ann', NULL, NULL, NULL)}: 'ann' is 0 as a number, so A returns the row, and B
--   none

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE name = 0;
SELECT id FROM staff WHERE name = '0';
