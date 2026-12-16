-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: a quotient is not read as a `GROUP BY` key or under `DISTINCT`, where MySQL compares the
--   digits it stored. `ROUND` of a division written in the call is an exact number, and grouped by
--   as one
-- argument: `SELECT DISTINCT x` is `SELECT x ... GROUP BY x`

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT DISTINCT ROUND(id / team, 1) AS r FROM staff;
SELECT ROUND(id / team, 1) AS r FROM staff GROUP BY ROUND(id / team, 1);
