-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: model
-- expect cvc5-bounded: model
-- cvc5-bound: 3
-- origin: a CHECK over a string, compared under utf8mb4_0900_bin, where 'X' is not 'x'
-- witness: staff = {(1, 'X', NULL, NULL, NULL)}: the CHECK keeps the row, A returns nothing, B 1

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40) NOT NULL,
  team INT,
  pay DECIMAL(10,2),
  joined DATE,
  CHECK (name <> "x")
);
SELECT id FROM staff WHERE name <> 'X';
SELECT id FROM staff;
