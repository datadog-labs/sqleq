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
-- origin: InnoDB holds a row to its parent only where its key column is not NULL, whatever MATCH
--   says: the reference carried is MATCH SIMPLE
-- argument: a staff row with no team row is one whose team is NULL, and only that

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  FOREIGN KEY (team) REFERENCES team (id) MATCH FULL
);
SELECT id FROM staff s WHERE NOT EXISTS (SELECT 1 FROM team t WHERE t.id = s.team);
SELECT id FROM staff WHERE team IS NULL;
