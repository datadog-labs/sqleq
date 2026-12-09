-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: error
-- expect sqleq-solver: no-plan
-- origin: MySQL matches a GROUP BY key that is an expression with a select item that is the whole
--   expression and with no part of one, so it rejects A, whose item reads `team` outside the key
--   `team + 1` (ERROR 1055). PostgreSQL matches the part, and read that way the pair is
--   equivalent: grouping by `team` as well splits no group. The dialect matches such a key with a
--   whole select item or ORDER BY key alone
-- witness: MySQL rejects A; B returns `(team + 1) * 2` once for each team

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT (team + 1) * 2 AS v FROM staff GROUP BY team + 1;
SELECT (team + 1) * 2 AS v FROM staff GROUP BY team + 1, team;
