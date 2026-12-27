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
-- origin: SQLite's LOWER and UPPER map the ASCII letters alone, so of two applied in turn the last
--   decides; PostgreSQL's map by a locale, under which that need not hold
-- argument: UPPER undoes what LOWER did to an ASCII letter and touches nothing else

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT UPPER(LOWER(name)), LOWER(UPPER(LOWER(name))) FROM staff;
SELECT UPPER(name), LOWER(name) FROM staff;
