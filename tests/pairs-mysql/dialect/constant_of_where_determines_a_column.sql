-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- origin: MySQL reads a dependence off an equality of a column with a value written out, a conjunct
--   of WHERE: every row A groups has the id 3, which determines the rest of the row. MySQL runs A;
--   PostgreSQL rejects it
-- argument: `id` is the primary key, so each side sees one row or none, and A groups it alone

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT team, name FROM staff WHERE id = 3 GROUP BY team;
SELECT team, name FROM staff WHERE id = 3;
