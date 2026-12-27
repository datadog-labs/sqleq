-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: a name in double quotes that names nothing is a string to SQLite, and is read as one
--   where its text is written nowhere else in the pair but in strings
-- argument: staff has no column ann and the query no alias of that name, so "ann" is the string
--   'ann'; and a quote sign in such a name is itself

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id FROM staff WHERE name = "ann" OR name = "O'Brien";
SELECT id FROM staff WHERE name = 'ann' OR name = 'O''Brien';
