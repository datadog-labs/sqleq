-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- origin: a LIKE with no wildcard is no equality in SQLite, where it is one in PostgreSQL: `=`
--   tells 'ANN' from 'ann'
-- witness: staff = {(1, 'ANN', NULL, NULL, NULL, NULL)}: A returns 1 and B nothing

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id FROM staff WHERE name LIKE 'ann';
SELECT id FROM staff WHERE name = 'ann';
