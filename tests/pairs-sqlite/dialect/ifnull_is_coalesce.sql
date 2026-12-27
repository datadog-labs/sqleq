-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- origin: SQLite's IFNULL is COALESCE of two values
-- argument: each returns its first argument where that is not NULL, and its second where it is

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT IFNULL(name, 'none'), IFNULL(pay, team) FROM staff;
SELECT COALESCE(name, 'none'), CASE WHEN pay IS NOT NULL THEN pay ELSE team END FROM staff;
