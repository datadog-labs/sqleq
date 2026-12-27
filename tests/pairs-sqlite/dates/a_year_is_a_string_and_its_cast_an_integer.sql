-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- origin: STRFTIME('%Y', x) is a string where nothing computes with it, and no number is equal
--   to a string in SQLite
-- witness: staff = {(1, NULL, NULL, NULL, NULL, '2014-03-05', NULL)}: A returns (1, '2014') and
--   B (1, 2014)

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
SELECT id, STRFTIME('%Y', joined) FROM staff;
SELECT id, CAST(STRFTIME('%Y', joined) AS INTEGER) FROM staff;
