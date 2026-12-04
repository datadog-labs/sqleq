-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- origin: a comparison read as a value is NULL where it is NULL, where IF(c, 1, 0) is 0
-- witness: staff = {(1, 'ann', NULL, NULL, NULL)}: A returns (1, NULL), B returns (1, 0)

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, pay > 100 AS high FROM staff;
SELECT id, IF(pay > 100, 1, 0) AS high FROM staff;
