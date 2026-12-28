-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- origin: the rows a LIMIT keeps follow SQLite's order of NULLs, which the dialect writes into
--   the slice
-- argument: SQLite's ascending order puts a NULL first, asked or not, and the first row's pay
--   is one value whichever row that is

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT pay FROM staff ORDER BY pay LIMIT 1;
SELECT pay FROM staff ORDER BY pay NULLS FIRST LIMIT 1;
