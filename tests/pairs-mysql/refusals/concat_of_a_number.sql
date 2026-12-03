-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL's CONCAT writes a number out as a string by its own rules (an integer, a DECIMAL at its
--   scale), which the plan has no operator for. The dialect reads CONCAT over strings only
-- argument: the two queries are one query, with the table named and not

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, CONCAT(name, team) AS c FROM staff;
SELECT s.id, CONCAT(s.name, s.team) AS c FROM staff s;
