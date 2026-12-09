-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL's DATE_ADD of a string reads the string as a date by rules of its own ('2024-1-5'
--   is one) and returns the string of the date it gives. The dialect follows DATE_ADD of a date
--   written out only, and refuses it of a string column
-- witness: staff = {(1, '2024-1-5', NULL, NULL, NULL)}: A returns 1, B nothing

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE DATE_ADD(name, INTERVAL 1 DAY) = '2024-01-06';
SELECT id FROM staff WHERE name = '2024-01-05';
