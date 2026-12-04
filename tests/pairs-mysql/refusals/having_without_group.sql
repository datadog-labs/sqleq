-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: HAVING in a query with no GROUP BY and no aggregate: MySQL filters the rows with it, as
--   WHERE does, where the standard, PostgreSQL and the plan make one group of them. The dialect
--   refuses it; with an aggregate of its own the query is one group to both
-- witness: staff = {(1, NULL, NULL, NULL, NULL), (2, NULL, NULL, NULL, NULL)}: A returns a row for
--   each of the two, B one row. Over an empty staff A returns nothing and B one row

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT 1 AS one FROM staff HAVING 1 = 1;
SELECT 1 AS one FROM staff HAVING COUNT(*) >= 0;
