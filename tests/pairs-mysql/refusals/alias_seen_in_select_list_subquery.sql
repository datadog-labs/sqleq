-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: in a subquery of a select list MySQL reads a name as an alias of that list before it
--   looks further out; PostgreSQL does not see the alias there and finds the column of the query
--   around. The dialect refuses a select alias named in a subquery of its own select list
-- witness: team = {(1, 'a'), (2, 'b')}, staff = {(1, NULL, 7, NULL, NULL)}: in A the name team is
--   the alias, t.id, so n is 1 on every row and A returns 1; in B it is staff's column, 7, no team
--   has that id and B returns nothing

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT s.id FROM staff s WHERE EXISTS (
  SELECT 1 FROM (SELECT t.id AS team, (SELECT COUNT(*) FROM team u WHERE u.id = team) AS n FROM team t) d
  WHERE d.n > 0);
SELECT s.id FROM staff s WHERE EXISTS (
  SELECT 1 FROM (SELECT t.id AS team, (SELECT COUNT(*) FROM team u WHERE u.id = s.team) AS n FROM team t) d
  WHERE d.n > 0);
