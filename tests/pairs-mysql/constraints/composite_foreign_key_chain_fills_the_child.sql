-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect cvc5-bounded: unknown
-- cvc5-bound: 3
-- origin: issue #603: a row that must name a row of another table by four columns, two of them
--   under a CHECK, was never drawn, so the table was empty on every trial and the pair had no
--   counterexample
-- witness: sitting = {('a', 'b', 'Fall', 2000, NULL, NULL)},
--   enrol = {('w', 'a', 'b', 'Fall', 2000, NULL)}: A returns 'w', B nothing

CREATE TABLE venue (hall varchar(12), room varchar(6), seats numeric(4,0), PRIMARY KEY (hall, room));
CREATE TABLE sitting (
  course varchar(8), part varchar(8),
  term varchar(6) CHECK (term IN ('Fall', 'Winter', 'Spring', 'Summer')),
  yr numeric(4,0) CHECK (yr > 1701 AND yr < 2100),
  hall varchar(12), room varchar(6),
  PRIMARY KEY (course, part, term, yr),
  FOREIGN KEY (hall, room) REFERENCES venue (hall, room)
);
CREATE TABLE enrol (
  who varchar(5), course varchar(8), part varchar(8), term varchar(6), yr numeric(4,0), mark varchar(2),
  PRIMARY KEY (who, course, part, term, yr),
  FOREIGN KEY (course, part, term, yr) REFERENCES sitting (course, part, term, yr)
);
SELECT who FROM enrol;
SELECT who FROM enrol WHERE mark IS NOT NULL;
