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
--   default sql_mode (a plain INSERT does not, so sqleq-fuzz never loads one). MySQL compares
--   MIN(joined) as the date it is, the least of them. A CASE that returns that value is NULL in
--   the same comparison, so A holds of no group whose least date is the zero date, though the
--   CASE as a select item gives the date. The dialect refuses a CASE or COALESCE that returns a
--   date MIN or MAX may take off a column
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
SELECT COUNT(*) AS n FROM staff HAVING CASE WHEN COUNT(*) > 0 THEN MIN(joined) END < DATE '2000-01-01';
SELECT COUNT(*) AS n FROM staff HAVING MIN(joined) < DATE '2000-01-01';
