-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- origin: MySQL's `/` is NULL of a zero divisor, and so is `ROUND` of it. The plan's function of
--   the dividend and the divisor says nothing of where it is NULL, so no prover takes it to be NULL
--   only where an operand is
-- witness: staff = {(1, NULL, 0, NULL, NULL)}: A returns 1, and B no row

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE ROUND(id / team, 2) IS NULL;
SELECT id FROM staff WHERE team IS NULL;
