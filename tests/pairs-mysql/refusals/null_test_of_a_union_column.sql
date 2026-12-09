-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL removes the duplicates of a UNION by a unique key on its columns. The WITH query
--   u is named twice, so it is materialized once and the WHERE is not moved into it; MySQL then
--   reads `x IS NULL OR x = 0` off the key as one row at most (EXPLAIN: a constant row), though
--   NULL and 0 are two rows. A returns one of them. It does the same where the UNION has a LIMIT,
--   stands under the ON of an outer join, or is joined on `x = y OR x IS NULL`, and it finds the
--   form in `NOT (x IS NOT NULL AND x <> 0)` too. The dialect refuses a null test of a column of
--   a UNION that removes duplicates, or of a query over one, other than as a condition of its own
-- witness: staff = {(1, NULL, NULL, NULL, NULL)}, team = {(0, a)}: A returns 0, B returns NULL
--   and 0

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
WITH u AS (SELECT staff.team AS x FROM staff UNION SELECT team.id FROM team) SELECT a.x FROM u a WHERE (a.x IS NULL OR a.x = 0) AND EXISTS (SELECT 1 FROM u b);
SELECT staff.team AS x FROM staff WHERE staff.team IS NULL OR staff.team = 0 UNION SELECT team.id FROM team WHERE team.id = 0;
