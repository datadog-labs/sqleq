-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: MySQL reads a dependence off an equality of two columns that is a conjunct of WHERE or of
--   the ON of an inner join: grouped by `s.team`, `t.id` is one value in each group, and so is
--   `t.title`, which the primary key `t.id` determines. MySQL runs A; PostgreSQL rejects it
-- argument: each group of A is the staff of one team that has a row, beside its one title: a row of B

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT s.team, t.title FROM staff s JOIN team t ON t.id = s.team GROUP BY s.team;
SELECT DISTINCT s.team, t.title FROM staff s JOIN team t ON t.id = s.team;
