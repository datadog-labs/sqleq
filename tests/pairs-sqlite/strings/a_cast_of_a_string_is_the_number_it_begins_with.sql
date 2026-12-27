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
-- origin: the year of a date cut out and cast to an integer, as text written for SQLite compares
--   it. The cast is the number the string begins with, a function of the string under a name of
--   the dialect's own
-- argument: SUBSTR and SUBSTRING are one function, and INT and INTEGER one type

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT id FROM staff WHERE CAST(SUBSTR(joined, 1, 4) AS INTEGER) > 2010;
SELECT id FROM staff WHERE CAST(SUBSTRING(joined, 1, 4) AS INT) > 2010;
