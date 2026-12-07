-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL runs a subquery that names no column around it once, and its value is then a
--   constant to MySQL as a literal is. Where it reads `code` off the key (holder, code) to give one
--   row for each holder, it cuts that constant to the three characters of the key first, lands on
--   'abc', finds that it is not 'abcdefgh', and drops the holder though it has an 'abd'. Joined
--   with the same one row, the two strings are compared as they are. The dialect reads a string
--   MySQL may compute once against a column only where no string column of the pair is shorter
--   than the string may be
-- witness: team = {(1, 'abcdefgh')}, badge = the eight rows (1, 1, 'abc'), (2, 1, 'abd'),
--   (3, 2, 'b'), (4, 2, 'c'), (5, 3, 'x'), (6, 3, 'y'), (7, 4, 'p'), (8, 4, 'q') four times over
--   under 32 ids, after ANALYZE TABLE badge (on the eight alone MySQL scans the key whole and both
--   sides return 1): A returns nothing, B returns 1

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
CREATE TABLE badge (id INT PRIMARY KEY, holder INT NOT NULL, code VARCHAR(3), KEY (holder, code));
SELECT DISTINCT holder FROM badge WHERE code IN ((SELECT title FROM team WHERE id = 1), 'abd');
SELECT DISTINCT b.holder FROM badge b LEFT JOIN team t ON t.id = 1 WHERE b.code IN (t.title, 'abd');
