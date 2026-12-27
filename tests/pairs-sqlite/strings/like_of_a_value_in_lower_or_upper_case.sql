-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- origin: LIKE over LOWER or UPPER of a value, which text written for SQLite puts there without
--   need: the match is of the value in lower case whichever was applied last
-- argument: LIKE ignores the case LOWER and UPPER change, and they change nothing else

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id FROM staff WHERE LOWER(name) LIKE '%ann%' OR UPPER(name) LIKE 'B_B';
SELECT id FROM staff WHERE name LIKE '%Ann%' OR name LIKE 'b_b';
