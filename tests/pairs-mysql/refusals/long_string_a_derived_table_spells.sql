-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL reads the query of a derived table in the table's place, so `d.other` is the
--   string 'abcdefgh' and `d.code` the column of badge, read off its key (holder, code). The plan
--   has two columns there and no constant. MySQL cuts the string to the three characters of the
--   key before it looks for the rows of each holder, and drops a holder that has an 'abd'. No
--   `code` is 'abcdefgh', so the condition is `code = 'abd'`. The dialect follows a string a query
--   spells into the columns above it, and compares it with a column only where no string column of
--   the pair is shorter
-- witness: badge = the eight rows (1, 1, 'abc'), (2, 1, 'abd'), (3, 2, 'b'), (4, 2, 'c'),
--   (5, 3, 'x'), (6, 3, 'y'), (7, 4, 'p'), (8, 4, 'q') four times over under 32 ids, after
--   ANALYZE TABLE badge (on the eight alone both sides return 1): A returns nothing, B returns 1

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
CREATE TABLE badge (id INT PRIMARY KEY, holder INT NOT NULL, code VARCHAR(3), KEY (holder, code));
SELECT DISTINCT d.holder FROM (SELECT holder, code, 'abcdefgh' AS other FROM badge) d WHERE d.code IN (d.other, 'abd');
SELECT DISTINCT holder FROM badge WHERE code = 'abd';
