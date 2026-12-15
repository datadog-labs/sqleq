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
-- origin: a FOREIGN KEY of two columns, one a DATE, to the columns of a primary key in its order
-- argument: every staff row names a shift by both columns, neither NULL, so no row passes the
--   NOT EXISTS

CREATE TABLE shift (team INT NOT NULL, day DATE NOT NULL, PRIMARY KEY (team, day));
CREATE TABLE staff (
  id INT PRIMARY KEY,
  team INT NOT NULL,
  day DATE NOT NULL,
  FOREIGN KEY (team, day) REFERENCES shift (team, day)
);
SELECT id FROM staff s WHERE NOT EXISTS (SELECT 1 FROM shift h WHERE h.team = s.team AND h.day = s.day);
SELECT id FROM staff WHERE 1 = 0;
