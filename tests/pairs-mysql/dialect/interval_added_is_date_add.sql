-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: to MySQL `d + INTERVAL n DAY` and ADDDATE(d, n) are DATE_ADD(d, INTERVAL n DAY), and a
--   date written out is a date where it is compared with one
-- argument: both sides compare the date a day after `joined` with the date 2024-01-06

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE joined + INTERVAL 1 DAY = '2024-01-06';
SELECT id FROM staff WHERE ADDDATE(joined, 1) = DATE '2024-01-06';
