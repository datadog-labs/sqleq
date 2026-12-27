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
-- origin: || is NULL where an operand is, and of two strings nowhere else
-- argument: the title is never NULL, so the join is NULL exactly where the name is

CREATE TABLE team (id INTEGER PRIMARY KEY, title TEXT NOT NULL, budget REAL, founded DATE);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER,
  pay INTEGER,
  rate REAL,
  joined DATE
);
SELECT s.id FROM staff AS s JOIN team AS t ON s.team = t.id WHERE s.name || t.title IS NULL;
SELECT s.id FROM staff AS s JOIN team AS t ON s.team = t.id WHERE s.name IS NULL;
