-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL reads a dependence off an equality in the ON of an outer join too: grouped by
--   `s.id`, `s.team` is one value in each group, so `t.id` is, and `t.title`. MySQL runs A. The
--   dialect reads no dependence off the ON of an outer join, and refuses A, which rests on one
-- argument: `id` is the primary key of staff and of team, so each staff row meets one team row or
--   none, and A groups each row of the join alone: a row of B

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT s.id, t.title FROM staff s LEFT JOIN team t ON t.id = s.team GROUP BY s.id;
SELECT s.id, t.title FROM staff s LEFT JOIN team t ON t.id = s.team;
