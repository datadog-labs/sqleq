-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL 8.4 asks a subquery of EXISTS for a row and drops its DISTINCT, which cannot
--   change whether there is one, and its GROUP BY the same way. It keeps the OFFSET, and then
--   skips rows of the query without the DISTINCT: where two rows have one team, it finds a second
--   distinct team. The same query as a derived table is run as written. The dialect refuses a
--   subquery of EXISTS that skips rows
-- witness: team = {(1, 'x')}, staff = {(1, NULL, 7, NULL, NULL), (2, NULL, 7, NULL, NULL)}: A
--   returns 1, B returns nothing

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM team WHERE EXISTS (SELECT DISTINCT team FROM staff LIMIT 1 OFFSET 1);
SELECT id FROM team WHERE EXISTS (SELECT 1 FROM (SELECT DISTINCT team FROM staff LIMIT 1 OFFSET 1) z);
