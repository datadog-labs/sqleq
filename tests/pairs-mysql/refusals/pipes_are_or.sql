-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: to MySQL `||` is OR (PIPES_AS_CONCAT is off by default): ('1' || '0') is 1, and 1 against
--   '10' is compared as numbers. To PostgreSQL it joins the two strings, and read that way the
--   pair is equivalent. The dialect refuses `||`
-- witness: staff = {(1, 'ann', NULL, NULL, NULL)}: A returns no row, and B the row

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE ('1' || '0') = '10';
SELECT id FROM staff;
