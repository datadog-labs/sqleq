-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:schema
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: a name in double quotes is read as a string only where its text is written nowhere else
--   in the pair: here it is an alias of the other query, which SQLite does not look at, and the
--   frontend leaves the name a name, an unknown column to the lowering
-- argument: staff has no column bob, so "bob" is the string 'bob'

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id FROM staff WHERE name = "bob";
SELECT id AS bob FROM staff WHERE name = 'bob';
