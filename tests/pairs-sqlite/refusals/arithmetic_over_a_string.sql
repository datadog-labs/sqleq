-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: in arithmetic SQLite reads a string as the number it begins with, and as 0 where it
--   begins with none; PostgreSQL rejects the text. Not read
-- witness: staff = {(1, 'a', NULL, NULL, NULL, NULL)}: A returns the row, since 'a' + 0 is 0, and B
--   does not

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id FROM staff WHERE name + 0 = 0;
SELECT id FROM staff WHERE name = '0';
