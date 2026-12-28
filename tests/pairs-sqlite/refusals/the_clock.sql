-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: not-comparable
-- expect sqleq-solver: no-plan
-- origin: the time value 'now' is the moment the statement runs at, which no pair is compared
--   under: the dialect refuses it written out, and the engine does not run it
-- argument: at one moment the two are one number, by a_year_in_arithmetic_is_the_integer_it_spells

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
SELECT id, STRFTIME('%Y', 'now') - STRFTIME('%Y', joined) FROM staff;
SELECT id, CAST(STRFTIME('%Y', 'now') AS INTEGER) - CAST(STRFTIME('%Y', joined) AS INTEGER) FROM staff;
