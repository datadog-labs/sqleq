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
-- origin: a string column against a number compares the string with the text of the number, and
--   not the number the string begins with
-- witness: staff = {(1, '01', NULL, NULL, NULL, NULL, NULL)}: '01' is not the string '1', so A
--   returns nothing, and B the row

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
SELECT id FROM staff WHERE name = 1;
SELECT id FROM staff WHERE CAST(name AS INTEGER) = 1;
