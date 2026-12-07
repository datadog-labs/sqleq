-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- origin: MySQL's CONCAT is NULL where one of its arguments is, which is what the plan's `||` says;
--   PostgreSQL's function of that name skips a NULL. The pair must not be proved
-- witness: staff = {(1, NULL, NULL, NULL, NULL)}: A returns NULL for the row, and B '!'

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, CONCAT(name, '!') AS c FROM staff;
SELECT id, CONCAT(COALESCE(name, ''), '!') AS c FROM staff;
