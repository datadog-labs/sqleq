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
-- origin: issue #408: a CHECK of a pair written in MySQL did not reach cvc5, whose model broke it
-- argument: MySQL refuses a row of staff whose team is not above 0, and no team is NULL, so the
--   filter keeps every row

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT NOT NULL,
  pay DECIMAL(10,2),
  joined DATE,
  CHECK (team > 0)
);
SELECT id FROM staff WHERE team > 0;
SELECT id FROM staff;
