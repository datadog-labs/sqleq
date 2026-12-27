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
-- origin: a column declared a date holds a string that spells no number, above every number: an
--   integer written out, and a string that spells one, which SQLite reads as the number beside
--   such a column
-- argument: a date is above 2020 and above '2020', the number, wherever it is not NULL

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
SELECT id FROM staff WHERE joined > 2020 OR seen >= '2020';
SELECT id FROM staff WHERE joined IS NOT NULL OR seen IS NOT NULL;
