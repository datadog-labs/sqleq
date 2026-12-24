-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect cvc5-bounded: unknown
-- cvc5-bound: 3
-- origin: a CHECK over MySQL's division, which a WHERE is refused for, is left out, so the
--   plan holds no CHECK and a model of cvc5 may break it
--   sqleq-cvc5's row breaks the CHECK, and MySQL refuses it: a candidate, not a model (#462)
-- argument: to MySQL team / 2 is exact, so team / 2 >= 1 holds where team >= 2 does, and no team
--   is NULL

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT NOT NULL,
  pay DECIMAL(10,2),
  joined DATE,
  CHECK (team / 2 >= 1)
);
SELECT id FROM staff WHERE team >= 2;
SELECT id FROM staff;
