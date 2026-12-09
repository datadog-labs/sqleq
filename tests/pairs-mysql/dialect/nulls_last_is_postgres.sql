-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: unsupported
-- origin: the mirror of nulls_first_ascending.sql: this pair is equivalent as PostgreSQL reads it, with
--   NULLs last in an ascending order, and must not be proved as MySQL reads it
-- witness: staff = {(1, 'ann', 5, NULL, NULL), (2, 'bob', NULL, NULL, NULL)}: A returns 2, the row with
--   the NULL team, and B returns 1

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff ORDER BY team, id LIMIT 1;
SELECT id FROM staff ORDER BY CASE WHEN team IS NULL THEN 1 ELSE 0 END, team, id LIMIT 1;
