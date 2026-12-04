-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: a DATE column holds a date of the year 0 where a plain INSERT put '0000-01-01' there,
--   and one day on from it is the zero date to MySQL, as a day moved back before 0001-01-01 is:
--   DATEDIFF of it is a number, and where MySQL writes it into a table of its own, as the rows of a
--   UNION here, it becomes the zero date a column holds, of which DATEDIFF is NULL. The dialect
--   refuses DATEDIFF and DATE_ADD of a date that may have been moved by days, forward too
-- witness: staff = {(1, NULL, NULL, NULL, 0000-01-01)}: A returns (1, -730485), B (1, NULL)

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, DATEDIFF(ADDDATE(joined, 1), DATE '2000-01-01') AS n FROM staff;
SELECT z.id, DATEDIFF(z.v, DATE '2000-01-01') AS n FROM (SELECT id, ADDDATE(joined, 1) AS v FROM staff UNION ALL SELECT id, ADDDATE(joined, 1) AS v FROM staff WHERE 1 = 0) z;
