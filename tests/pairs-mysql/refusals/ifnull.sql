-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL's IFNULL. Not read yet: the dialect reads no function but COUNT, SUM, MIN, MAX and
--   COALESCE
-- argument: IFNULL(a, b) is COALESCE(a, b)

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, IFNULL(team, 0) AS t FROM staff;
SELECT id, COALESCE(team, 0) AS t FROM staff;
