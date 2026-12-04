-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: MySQL, as PostgreSQL, reads a whole number written as a GROUP BY key, in parentheses as
--   well, as a position in the select list, and groups by the item there
-- argument: A groups by its second item, name, then its first, team: the keys of B

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT team, name, COUNT(*) AS n FROM staff GROUP BY (2), 1;
SELECT team, name, COUNT(*) AS n FROM staff GROUP BY name, team;
