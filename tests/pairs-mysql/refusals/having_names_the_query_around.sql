-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL looks a name of HAVING up among the select items, then among the GROUP BY keys,
--   then in the queries around, and never among the columns of the query's own tables. Here
--   `pay` is no select item and no key of the subquery, so it is the `pay` of the staff around,
--   and the subquery is empty or not by the row it is asked for. PostgreSQL, and the lowering,
--   read the `pay` of the subquery's own staff, which its key determines. The dialect refuses a
--   column of the query's own tables in HAVING that is not the one column of that name among the
--   select items and the keys
-- witness: staff = {(1, NULL, NULL, 50.00, NULL), (2, NULL, NULL, 500.00, NULL)}: A returns 2,
--   B returns 1 and 2

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT a.id FROM staff a WHERE EXISTS (SELECT b.name FROM staff b GROUP BY b.id HAVING pay > 100);
SELECT a.id FROM staff a WHERE EXISTS (SELECT b.name FROM staff b WHERE b.pay > 100 GROUP BY b.id);
