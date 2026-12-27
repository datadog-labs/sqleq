-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: ABS of a string is a float whatever the string spells, where `/` reads a string of
--   digits as an integer: so a string is read as its integer by arithmetic alone
-- witness: staff = {(1, NULL, NULL, NULL, NULL, '2014-03-05', NULL)}: A returns (1, 671.33...) and
--   B (1, 671)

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
SELECT id, ABS(STRFTIME('%Y', joined)) / 3 FROM staff;
SELECT id, STRFTIME('%Y', joined) / 3 FROM staff;
