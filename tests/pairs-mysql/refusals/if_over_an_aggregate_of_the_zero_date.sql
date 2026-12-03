-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: the spelling of refusals/case_over_an_aggregate_of_the_zero_date.sql only MySQL has. A
--   DATE column may hold the zero date 0000-00-00, which INSERT IGNORE stores under the default
--   sql_mode (a plain INSERT does not, so sqleq-fuzz never loads one). MySQL compares MIN(joined)
--   as the date it is; the IF that returns it is NULL in the same comparison, as an IFNULL is.
--   The dialect reads IF as a CASE, and refuses a CASE that returns a date MIN or MAX may take
--   off a column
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
SELECT COUNT(*) AS n FROM staff HAVING IF(COUNT(*) > 0, MIN(joined), NULL) < DATE '2000-01-01';
SELECT COUNT(*) AS n FROM staff HAVING MIN(joined) < DATE '2000-01-01';
