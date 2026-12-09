-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- origin: SUM over a comparison counts the rows where it holds, and is NULL in a group where
--   it is NULL on every row: there the comparison is NULL, not 0
-- witness: staff = {(1, 'ann', 1, NULL, NULL)}: A returns (1, NULL), B returns (1, 0)

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT team, SUM(pay > 100) AS n FROM staff GROUP BY team;
SELECT team, SUM(IF(pay > 100, 1, 0)) AS n FROM staff GROUP BY team;
