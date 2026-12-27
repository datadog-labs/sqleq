-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: proved
-- origin: a LIKE with no wildcard is the equality of the value in lower case and the pattern in
--   lower case. The solver knows nothing of LIKE; cvc5 reads the pattern and proves it
-- argument: a pattern with no % and no _ matches the one string it spells, in any case of its
--   ASCII letters

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id FROM staff WHERE name LIKE 'Ann';
SELECT id FROM staff WHERE LOWER(name) = 'ann';
