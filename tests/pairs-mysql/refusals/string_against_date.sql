-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL compares a DATE column with a string constant as dates, by rules of its own for what
--   text is a date. The dialect reads the typed literal only, and refuses the string
-- argument: '2024-01-05' is the date DATE '2024-01-05' when MySQL converts it for the comparison

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE joined = '2024-01-05';
SELECT id FROM staff WHERE joined = DATE '2024-01-05';
