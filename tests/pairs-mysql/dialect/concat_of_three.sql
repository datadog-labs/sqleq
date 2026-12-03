-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: MySQL's CONCAT over strings, read as `||` from the left
-- argument: CONCAT(a, b, c) is CONCAT(CONCAT(a, b), c): the three strings in a row, or NULL where one
--   of them is

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, CONCAT(name, ' of ', name) AS c FROM staff;
SELECT id, CONCAT(CONCAT(name, ' of '), name) AS c FROM staff;
