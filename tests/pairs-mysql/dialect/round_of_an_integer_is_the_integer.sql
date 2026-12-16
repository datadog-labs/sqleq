-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: MySQL returns `ROUND` of an integer as the integer it is, a BIGINT, whatever the digits
--   it names from 0 up
-- argument: id and team are integers, which no rounding to 0 or 2 digits past the point changes

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT ROUND(id) AS r, ROUND(team, 2) AS t FROM staff;
SELECT id AS r, team AS t FROM staff;
