-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: IN with a string on the left, a DATE in the list and a value that is no date compares all
--   of them as dates and times to MySQL, the strings with one another too: '2024-1-5' is
--   '2024-01-05' there. Compared one pair at a time, as PostgreSQL reads IN, the two strings differ
--   and the pair is equivalent. The dialect refuses a string beside a date in IN or BETWEEN unless
--   every other operand is a date
-- witness: staff = {(1, NULL, NULL, NULL, NULL)}: A returns 1, B nothing

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE '2024-01-05' IN (joined, '2024-1-5');
SELECT id FROM staff WHERE joined = '2024-01-05';
