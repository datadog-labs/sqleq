-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- origin: LENGTH, LOWER, UPPER, INSTR, TRIM and SUBSTR are NULL where an argument is and nowhere
--   else, which the provers are told
-- argument: each is NULL exactly where the name is

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id FROM staff WHERE LENGTH(name) IS NULL OR UPPER(name) IS NULL OR INSTR(name, 'a') IS NULL OR TRIM(name) IS NULL OR SUBSTR(name, -1) IS NULL;
SELECT id FROM staff WHERE name IS NULL;
