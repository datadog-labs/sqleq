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
-- origin: the commonest arithmetic over dates in SQLite, a difference of years. STRFTIME('%Y', x)
--   is a string of digits, which `-` reads as the integer the cast reads: one plan
-- argument: to arithmetic a string is the number it begins with, an integer where the string
--   spells one; under %Y the string is digits with a sign at most

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE,
  seen DATETIME
);
SELECT id FROM staff WHERE STRFTIME('%Y', seen) - STRFTIME('%Y', joined) > 5;
SELECT id FROM staff WHERE CAST(STRFTIME('%Y', seen) AS INTEGER) - CAST(STRFTIME('%Y', joined) AS INTEGER) > 5;
