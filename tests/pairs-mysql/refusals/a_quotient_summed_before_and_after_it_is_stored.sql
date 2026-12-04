-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL shows id / 3 to four places and keeps nine: 1 / 3 is 0.333333333 to it. A
--   merges its derived table into the query and sums the nine; B's `SELECT DISTINCT` makes MySQL
--   write the derived table first, at four places, and sum those. Read as one function of id on
--   both sides, the pair is equivalent (id is a key, so DISTINCT drops nothing)
-- witness: staff = {(1, NULL, NULL, NULL, NULL), (4, NULL, NULL, NULL, NULL)}: A returns 1.6667
--   and B returns 1.6666

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT SUM(x.q) AS s FROM (SELECT id, id / 3 AS q FROM staff) x;
SELECT SUM(x.q) AS s FROM (SELECT DISTINCT id, id / 3 AS q FROM staff) x;
