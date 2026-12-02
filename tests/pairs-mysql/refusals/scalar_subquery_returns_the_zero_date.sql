-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: a DATE column may hold the zero date 0000-00-00, which INSERT IGNORE stores under the
--   default sql_mode (a plain INSERT does not, so sqleq-fuzz never loads one). MySQL reads it as a
--   date, the least of them, except where a scalar subquery returns it into an expression: there
--   the expression reads NULL, and `joined = (SELECT MIN(joined) ...)` holds of no row. Joined
--   with the same one row, the date is found. The dialect refuses a scalar subquery that returns
--   a date off a column
-- witness: staff = {(1, NULL, NULL, NULL, 0000-00-00)}, the row `INSERT IGNORE INTO staff VALUES
--   (1, NULL, NULL, NULL, '0000-00-00')` leaves: A returns nothing, B returns 1

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE joined = (SELECT MIN(joined) FROM staff);
SELECT a.id FROM staff a JOIN (SELECT MIN(joined) AS first FROM staff) z ON a.joined = z.first;
