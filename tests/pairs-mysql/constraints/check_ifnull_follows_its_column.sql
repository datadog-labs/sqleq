-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: proved
-- expect cvc5-bounded: no-model
-- cvc5-bound: 3
-- origin: a CHECK whose literals meet a string column through IFNULL, which MySQL compares
--   under the column's collation, utf8mb4_0900_bin, as the plan does: carried
-- argument: IFNULL(name, 'x') <> 'X' refuses a name 'X' and keeps a NULL one, where 'x' is
--   not 'X'

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE,
  CHECK (IFNULL(name, 'x') <> 'X')
);
SELECT id FROM staff WHERE name <> 'X' OR name IS NULL;
SELECT id FROM staff;
