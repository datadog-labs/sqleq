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
-- origin: only a column gives the other side its affinity: pay + 0 is a number with none, so
--   '10' beside it stays a string, and a number equals no string. PostgreSQL reads the string as
--   a number on both sides
-- witness: staff = {(1, NULL, NULL, 10, NULL, NULL, NULL)}: A returns nothing and B the row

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
SELECT id FROM staff WHERE pay + 0 = '10';
SELECT id FROM staff WHERE pay = '10';
