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
-- origin: a CHECK keeps a row on which it is NULL, as the condition of its violation does
-- witness: staff = {(1, 'a', NULL, NULL, NULL)}: A returns nothing, B returns 1

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE,
  CHECK (team > 0)
);
SELECT id FROM staff WHERE team > 0;
SELECT id FROM staff;
