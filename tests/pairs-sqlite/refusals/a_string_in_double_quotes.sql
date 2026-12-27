-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:schema
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: a name in double quotes that names no column is a string to SQLite, and an unknown
--   column to the lowering
-- argument: staff has no column ann, so "ann" is the string 'ann'

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id FROM staff WHERE name = "ann";
SELECT id FROM staff WHERE name = 'ann';
