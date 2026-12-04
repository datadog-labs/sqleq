-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: to MySQL `CROSS JOIN` takes `ON` as `JOIN` does; PostgreSQL does not read the spelling. The
--   dialect reads it as the inner join
-- argument: `CROSS JOIN ... ON c` is `JOIN ... ON c`

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT s.id, t.title FROM staff s CROSS JOIN team t ON s.team = t.id;
SELECT s.id, t.title FROM staff s JOIN team t ON s.team = t.id;
