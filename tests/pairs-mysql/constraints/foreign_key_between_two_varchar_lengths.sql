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
-- origin: MySQL takes a FOREIGN KEY between VARCHARs of two lengths and compares their values under
--   the one collation of the pair, as the plan compares strings
-- argument: every staff row names a team code, so no row passes the NOT EXISTS

CREATE TABLE team (code VARCHAR(8) PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team VARCHAR(20) NOT NULL,
  FOREIGN KEY (team) REFERENCES team (code)
);
SELECT id FROM staff s WHERE NOT EXISTS (SELECT 1 FROM team t WHERE t.code = s.team);
SELECT id FROM staff WHERE 1 = 0;
