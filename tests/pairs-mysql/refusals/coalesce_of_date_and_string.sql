-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: to MySQL COALESCE of a DATE and a string is a string, so the comparison is of two strings;
--   to PostgreSQL both are dates, and read that way the pair is equivalent. The dialect refuses
--   a COALESCE across the two kinds
-- witness: staff = {(1, 'ann', NULL, NULL, NULL)}: A compares the strings '2024-01-05' and '2024-1-5'
--   and returns no row; B returns the row

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE COALESCE(joined, '2024-01-05') = '2024-1-5';
SELECT id FROM staff WHERE joined IS NULL OR joined = DATE '2024-01-05';
