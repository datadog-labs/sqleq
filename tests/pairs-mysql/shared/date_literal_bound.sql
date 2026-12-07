-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: the MySQL dialect reads a typed date literal, DATE 'YYYY-MM-DD', and compares it with a DATE
--   column as PostgreSQL does
-- argument: over two dates `NOT a < b` is `a >= b`, and both are unknown where joined is NULL

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE joined >= DATE '2024-01-01';
SELECT id FROM staff WHERE NOT joined < DATE '2024-01-01';
