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
-- origin: a date function is a function of its modifiers in the order they are written in
-- witness: staff = {(1, NULL, NULL, NULL, NULL, '2014-03-05', NULL)}: A returns (1, '2014-03-02')
--   and B (1, '2014-03-01')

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
SELECT id, DATE(joined, 'start of month', '+1 day') FROM staff;
SELECT id, DATE(joined, '+1 day', 'start of month') FROM staff;
