-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- origin: MySQL reads a dependence off a UNIQUE key whose columns are all NOT NULL, as off a
--   primary key: grouped by `code`, `staff` is one value in each group, and MySQL runs A.
--   PostgreSQL reads one off a primary key alone, and rejects A
-- argument: no two badges have one code, so each group of A is one badge: a row of B

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
CREATE TABLE badge (id INT PRIMARY KEY, code VARCHAR(10) NOT NULL UNIQUE, staff INT);
SELECT code, staff FROM badge GROUP BY code;
SELECT code, staff FROM badge;
