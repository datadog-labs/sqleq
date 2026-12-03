-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: a day before 0001-01-01 is the zero date 0000-00-00 to MySQL, and a scalar subquery that
--   returns it into an expression reads NULL there: `(SELECT ...) < DATE '2000-01-01'` holds of no
--   row. Joined with the same one row, the date is found. No zero date is stored here; a plain
--   INSERT of 0001-01-01 is the whole instance (sqleq-fuzz loads no date that early). The dialect
--   refuses a scalar subquery that returns a date moved by days
-- witness: staff = {(1, NULL, NULL, NULL, 0001-01-01)}: A returns nothing, B returns 1

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE (SELECT MIN(joined - INTERVAL 1 DAY) FROM staff) < DATE '2000-01-01';
SELECT a.id FROM staff a JOIN (SELECT MIN(joined - INTERVAL 1 DAY) AS first FROM staff) z ON z.first < DATE '2000-01-01';
