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
-- origin: MySQL 8.4 parses a REFERENCES written on a column and ignores it: no foreign key is made,
--   so the column holds any value. Written as a table's FOREIGN KEY, this pair is equivalent
--   (foreign_key_makes_not_exists_empty.sql)
-- witness: team = {}, staff = {(1, NULL, 2)}: A returns 1, B returns nothing

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT NOT NULL REFERENCES team (id)
);
SELECT id FROM staff s WHERE NOT EXISTS (SELECT 1 FROM team t WHERE t.id = s.team);
SELECT id FROM staff WHERE 1 = 0;
