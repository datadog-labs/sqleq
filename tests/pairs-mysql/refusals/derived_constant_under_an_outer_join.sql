-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL merges the derived table s into the query around it and folds its column
--   `1 + 1` to a constant. On a row the LEFT JOIN fills with NULL it reads that constant in
--   WHERE, so `s.two IS NULL` holds of no row and A loses every team no staff row names; the
--   same row's select list shows NULL. With `derived_merge=off` A returns those teams, as B
--   does. A bare literal is read as its value there too, where a later join or IN compares the
--   column. The dialect refuses a merged query under an outer join that selects anything but
--   columns and NULL
-- witness: team = {(1, a), (2, b)}, staff = {(10, NULL, 1, NULL, NULL)}: A returns nothing,
--   B returns 2

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT team.id FROM team LEFT JOIN (SELECT staff.team, 1 + 1 AS two FROM staff) s ON s.team = team.id WHERE s.two IS NULL;
SELECT team.id FROM team WHERE NOT EXISTS (SELECT 1 FROM staff WHERE staff.team = team.id);
