-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- origin: MySQL's DATE_ADD is NULL where the date it gives is past 9999-12-31, so it is NULL where
--   its arguments are not. The plan's function says nothing of where it is NULL; a prover that read
--   it as NULL on NULL alone would prove this pair
-- witness: staff = {(1, NULL, NULL, NULL, 9999-12-31)}: A returns 1, B nothing

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE DATE_ADD(joined, INTERVAL 1 DAY) IS NULL;
SELECT id FROM staff WHERE joined IS NULL;
