-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- origin: with a modifier DATETIME keeps its name in the plan: under the modifier `subsec` it
--   writes the fraction of the second, which the format does not
-- witness: staff = {(1, 'subsec', NULL, NULL, NULL, NULL, '2014-03-05 10:11:12')}: A returns
--   (1, '2014-03-05 10:11:12.000') and B (1, '2014-03-05 10:11:12'). The engine draws the word
--   only where the pair writes it, and a query that calls a date function and writes it is
--   refused, so the engine finds nothing here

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
SELECT id, DATETIME(seen, name) FROM staff;
SELECT id, STRFTIME('%Y-%m-%d %H:%M:%S', seen, name) FROM staff;
