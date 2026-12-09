-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL rounds a day count with a fraction to a whole one, half away from zero: INTERVAL
--   1.5 DAY is two days. To PostgreSQL it is a day and twelve hours, and the date a time of day
--   that equals no date. The dialect reads a whole number of days written out, and refuses this one
-- argument: DATE_ADD(joined, INTERVAL 1.5 DAY) is 2024-01-07 where `joined` is 2024-01-05, and on
--   no other day

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE DATE_ADD(joined, INTERVAL 1.5 DAY) = DATE '2024-01-07';
SELECT id FROM staff WHERE joined = DATE '2024-01-05';
