-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: MySQL's DATEDIFF counts the days between the days of its arguments: of a DATETIME, its
--   day, which DATE() gives, and of a date written out, that date
-- argument: DATEDIFF(at, x) is DATEDIFF(DATE(at), x), and '2024-01-01' there is DATE '2024-01-01'

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
CREATE TABLE visit (id INT PRIMARY KEY, staff INT, at DATETIME);
SELECT id, DATEDIFF(at, DATE '2024-01-01') AS n FROM visit;
SELECT id, DATEDIFF(DATE(at), '2024-01-01') AS n FROM visit;
