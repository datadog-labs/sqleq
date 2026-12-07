-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- origin: where a GROUP BY key is the column of a name, written as that name, MySQL reads the name
--   in HAVING as the column and not as the select alias of the same name (and warns, 1052). Read
--   as the alias, `team` in A would be `id`
-- argument: both sides keep the groups whose team is past 2

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id AS team, COUNT(*) AS n FROM staff GROUP BY team, id HAVING team > 2;
SELECT id AS team, COUNT(*) AS n FROM staff WHERE team > 2 GROUP BY team, id;
