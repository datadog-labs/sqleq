-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: a date written out in a string, moved by days, is the string of the date it gives to
--   MySQL, which compares it with a DATE as that date
-- argument: DATE_SUB('2024-01-31', INTERVAL 30 DAY) is the string '2024-01-01', and that string
--   against a DATE is DATE '2024-01-01'

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE joined >= DATE_SUB('2024-01-31', INTERVAL 30 DAY);
SELECT id FROM staff WHERE joined >= '2024-01-01';
