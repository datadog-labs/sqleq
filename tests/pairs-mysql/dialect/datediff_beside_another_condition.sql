-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- origin: a DATEDIFF compared with a number is a condition of its own, which a prover may move
--   about as any other
-- argument: the two sides are one OR, of the same two conditions, written in either order

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE DATEDIFF(joined, '2024-01-01') > 4 OR team = 3;
SELECT id FROM staff WHERE team = 3 OR DATEDIFF(joined, DATE '2024-01-01') > 4;
