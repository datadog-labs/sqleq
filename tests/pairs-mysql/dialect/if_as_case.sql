-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: MySQL's IF, read as a CASE of one WHEN
-- argument: IF(c, a, b) is a where c is true and b where it is false or NULL, as CASE WHEN c THEN a
--   ELSE b END is

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, IF(pay > 100, 'high', 'low') AS band FROM staff;
SELECT id, CASE WHEN pay > 100 THEN 'high' ELSE 'low' END AS band FROM staff;
