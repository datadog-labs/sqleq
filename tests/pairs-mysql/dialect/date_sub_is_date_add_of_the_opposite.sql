-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: MySQL's DATE_SUB(d, INTERVAL n DAY) is DATE_ADD(d, INTERVAL -n DAY), the zero date and
--   NULL it gives past either end of the calendar included
-- argument: the dialect reads both as one function of the date and the day count, -7 in each

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, DATE_SUB(joined, INTERVAL 7 DAY) AS d FROM staff;
SELECT id, DATE_ADD(joined, INTERVAL -7 DAY) AS d FROM staff;
