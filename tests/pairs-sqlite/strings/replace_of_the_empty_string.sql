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
-- origin: REPLACE is no function that is NULL wherever an argument is: of the empty string to look
--   for it returns the value, whatever is to be put for it. A prover told otherwise proves this
--   pair
-- witness: staff = {(1, 'ann', NULL, NULL, NULL, NULL)}: A returns nothing and B returns 1

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id FROM staff WHERE REPLACE(name, '', NULL) IS NULL;
SELECT id FROM staff;
