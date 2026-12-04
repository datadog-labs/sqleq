-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: inside an aggregate of HAVING MySQL reads a name as the column of the query's tables that
--   has it, not as the select alias it reads there outside one: `SUM(team)` in A sums `staff.team`,
--   not `id`. Read as the alias, the pair is equivalent. The dialect refuses a select alias named
--   inside an aggregate or a subquery of HAVING
-- witness: staff = {(3, NULL, 0, NULL, NULL)}: A returns nothing, B returns (3, 1)

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id AS team, COUNT(*) AS n FROM staff GROUP BY id HAVING SUM(team) > 2;
SELECT id AS team, COUNT(*) AS n FROM staff GROUP BY id HAVING SUM(id) > 2;
