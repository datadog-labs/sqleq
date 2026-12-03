-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- origin: MySQL reads a name of HAVING as a select alias before it reads it as a column of the
--   query's tables: `team` in A is the alias of `id`. PostgreSQL reads the column `staff.team`,
--   which the key `id` determines, and read that way the pair is not equivalent: on
--   staff = {(3, NULL, 0, NULL, NULL)} A returns nothing and B returns (3, 1)
-- argument: A keeps the groups whose id is past 2, and so does the WHERE of B

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id AS team, COUNT(*) AS n FROM staff GROUP BY id HAVING team > 2;
SELECT id AS team, COUNT(*) AS n FROM staff WHERE id > 2 GROUP BY id;
