-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: error
-- expect sqleq-solver: no-plan
-- origin: MySQL matches an expression that holds a query with no other written alike, so the
--   GROUP BY key of A, a subquery, is not the select item written as it, and the item reads
--   `staff.team`, which no key determines (ERROR 1055). B names the item by its alias, which is
--   its own key. PostgreSQL matches the two by their trees, and read that way the pair is
--   equivalent; the dialect matches the subquery only with the item it is
-- witness: MySQL rejects A; B returns each team's highest id with the number of its staff

CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT (SELECT MAX(s2.id) FROM staff s2 WHERE s2.team = staff.team) AS m, COUNT(*) AS n FROM staff GROUP BY (SELECT MAX(s2.id) FROM staff s2 WHERE s2.team = staff.team);
SELECT (SELECT MAX(s2.id) FROM staff s2 WHERE s2.team = staff.team) AS m, COUNT(*) AS n FROM staff GROUP BY m;
