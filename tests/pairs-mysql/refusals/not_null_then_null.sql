-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: of NULL and NOT NULL on one column MySQL goes by the last: `NOT NULL NULL` is a column
--   that holds NULL, where a reader that takes NOT NULL from wherever it stands has one that does
--   not, and counts its values as it counts the rows. PostgreSQL rejects the declaration. The
--   dialect refuses a column that says both
-- witness: desk = {(1, NULL)}: A returns 0, B returns 1

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
CREATE TABLE desk (id INT PRIMARY KEY, staff INT NOT NULL NULL);
SELECT COUNT(staff) AS n FROM desk;
SELECT COUNT(*) AS n FROM desk;
