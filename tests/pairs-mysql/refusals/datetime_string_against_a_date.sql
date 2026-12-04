-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL compares a DATE with a date and a time written in a string as two dates and times,
--   the DATE at its midnight. PostgreSQL reads the string as a date and drops the time, and read
--   that way the pair is not equivalent (`joined` = 2024-01-05). The dialect refuses a string
--   against a date unless it is a date written out
-- argument: a DATE is before 2024-01-05 12:00:00 when it is 2024-01-05 or before

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE joined < '2024-01-05 12:00:00';
SELECT id FROM staff WHERE joined <= DATE '2024-01-05';
