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
-- origin: a FOREIGN KEY from a table to its own primary key
-- argument: every boss named is a row of staff, so no row with a boss passes the NOT EXISTS

CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  boss INT,
  FOREIGN KEY (boss) REFERENCES staff (id)
);
SELECT id FROM staff s WHERE boss IS NOT NULL AND NOT EXISTS (SELECT 1 FROM staff b WHERE b.id = s.boss);
SELECT id FROM staff WHERE 1 = 0;
