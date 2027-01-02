-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: proved
-- expect lean: unsupported
-- origin: issue #603: the rows the constraint trials draw by a CHECK are rows Postgres accepted under it, so a filter the CHECK implies drops none
-- argument: yr is a column of the primary key, so never NULL, and a numeric(4,0) holds whole numbers, of which those above 1701 and below 2100 are 1702 to 2099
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
SELECT course FROM sitting;
SELECT course FROM sitting WHERE yr >= 1702 AND yr <= 2099;
