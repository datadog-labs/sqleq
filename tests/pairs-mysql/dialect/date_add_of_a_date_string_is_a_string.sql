-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- origin: MySQL's DATE_ADD of a date written out in a string is the string of the date it gives,
--   '2024-01-06', and compared with another string it is compared as one, here with a date and a
--   time it is not. To PostgreSQL it is a date and a time, equal to the other. The dialect reads it
--   as the string MySQL computes
-- witness: staff = {(1, NULL, NULL, NULL, NULL)}: A returns nothing, B returns 1

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE DATE_ADD('2024-01-05', INTERVAL 1 DAY) = '2024-01-06 00:00:00';
SELECT id FROM staff;
