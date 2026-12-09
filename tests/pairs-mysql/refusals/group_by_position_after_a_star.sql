-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: a GROUP BY position counts the columns a `*` of the select list expands to. The dialect
--   refuses a position at or after a `*`, as the PostgreSQL lowering does
-- argument: position 1 is `staff.id`, the primary key, so each group of A is one row: a row of B

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT staff.*, COUNT(*) AS n FROM staff GROUP BY 1;
SELECT staff.*, 1 AS n FROM staff;
