-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: in a DATE or DATETIME column declared NOT NULL, MySQL's IS NULL finds the zero date
--   0000-00-00, which INSERT IGNORE stores under the default sql_mode (a plain INSERT does not, so
--   sqleq-fuzz never loads one). The plan's column is NOT NULL and the test is false on every row.
--   The dialect refuses a null test on a date where such a column is in sight
-- witness: absence = {(1, 0000-00-00)}, the row `INSERT IGNORE INTO absence VALUES (1,
--   '0000-00-00')` leaves: A returns 1, B nothing

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
CREATE TABLE absence (id INT PRIMARY KEY, day_off DATE NOT NULL);
SELECT id FROM absence WHERE day_off IS NULL;
SELECT id FROM absence WHERE 1 = 0;
