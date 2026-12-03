-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- origin: MySQL's IF takes its third argument where the condition is NULL, as it does where it is
--   false: with the condition negated and the results swapped, the two differ there
-- witness: staff = {(1, 'ann', NULL, NULL, NULL)}: pay is NULL, so A returns 'low' and B 'high'

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id, IF(pay > 100, 'high', 'low') AS band FROM staff;
SELECT id, IF(pay <= 100, 'low', 'high') AS band FROM staff;
