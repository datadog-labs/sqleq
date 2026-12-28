-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: the ways SQLite text writes a quotient that is not cut: a cast of either operand to
--   REAL, and a product with 1.0, which is the float of an integer to the last bit
-- argument: each makes pay the float of it before the division, and SQLite makes team one beside
--   it

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT CAST(pay AS REAL) / team FROM staff;
SELECT pay * 1.0 / team FROM staff;
