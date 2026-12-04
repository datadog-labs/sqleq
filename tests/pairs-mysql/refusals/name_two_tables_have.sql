-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: `id` is a column of both tables. PostgreSQL rejects the name without its table wherever
--   it stands, so the lowering never had to choose and takes the first table's. MySQL rejects it
--   in WHERE, in ON and in the select list, and in GROUP BY reads the select item of that name,
--   here `t.id`. The dialect refuses a column named without its table where two tables in reach
--   have one
-- witness: staff = {(1, NULL, 2, NULL, NULL), (3, NULL, 2, NULL, NULL)}, team = {(2, 'x')}: A
--   returns one row (2, 2), B returns (2, 1) twice

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT t.id, COUNT(*) AS n FROM staff s JOIN team t ON s.team = t.id GROUP BY t.title, id;
SELECT t.id, COUNT(*) AS n FROM staff s JOIN team t ON s.team = t.id GROUP BY t.title, s.id;
