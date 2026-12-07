-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: a date moved by days before 0001-01-01 is the zero date to MySQL, which it computes and
--   which equals the zero date a column holds, but DATEDIFF of it is a number, and of the other
--   NULL; where MySQL writes it into a table of its own, as the rows of a UNION here, it becomes
--   the other. The dialect refuses DATEDIFF and DATE_ADD of a date that may have been moved back
-- witness: staff = {(1, NULL, NULL, NULL, 0001-01-01)}: A returns (1, -730485), B (1, NULL)

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, DATEDIFF(ADDDATE(joined, -1), DATE '2000-01-01') AS n FROM staff;
SELECT z.id, DATEDIFF(z.v, DATE '2000-01-01') AS n FROM (SELECT id, ADDDATE(joined, -1) AS v FROM staff UNION ALL SELECT id, ADDDATE(joined, -1) AS v FROM staff WHERE 1 = 0) z;
