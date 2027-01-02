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
-- expect cvc5-bounded: unknown
-- cvc5-bound: 3
-- origin: issue #603: a row that must name a row of another table by four NOT NULL columns, two
--   of them under a CHECK, was never drawn, so the table was empty on every trial and the pair
--   had no counterexample
-- witness: sitting = {('a', 'b', 'Fall', 2000, NULL, NULL)},
--   enrol = {('w', 'a', 'b', 'Fall', 2000, NULL)}: A returns 'w', B nothing

CREATE TABLE venue (hall TEXT NOT NULL, room TEXT NOT NULL, seats INTEGER, PRIMARY KEY (hall, room));
CREATE TABLE sitting (
  course TEXT NOT NULL, part TEXT NOT NULL,
  term TEXT NOT NULL CHECK (term IN ('Fall', 'Winter', 'Spring', 'Summer')),
  yr INTEGER NOT NULL CHECK (yr > 1701 AND yr < 2100),
  hall TEXT, room TEXT,
  PRIMARY KEY (course, part, term, yr),
  FOREIGN KEY (hall, room) REFERENCES venue (hall, room)
);
CREATE TABLE enrol (
  who TEXT NOT NULL, course TEXT NOT NULL, part TEXT NOT NULL, term TEXT NOT NULL, yr INTEGER NOT NULL, mark TEXT,
  PRIMARY KEY (who, course, part, term, yr),
  FOREIGN KEY (course, part, term, yr) REFERENCES sitting (course, part, term, yr)
);
SELECT who FROM enrol;
SELECT who FROM enrol WHERE mark IS NOT NULL;
