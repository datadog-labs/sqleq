-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- origin: a control for the MySQL dialect: a pair that differs in both dialects must not be proved in
--   this one either
-- witness: staff = {(1, 'ann', NULL, NULL, NULL)}, team = {}: A returns the row, and B none

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT s.id FROM staff s LEFT JOIN team t ON s.team = t.id;
SELECT s.id FROM staff s JOIN team t ON s.team = t.id;
