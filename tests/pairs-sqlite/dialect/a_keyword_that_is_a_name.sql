-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- origin: VIRTUAL and MATCH are keywords SQLite's grammar has a place for only after CREATE and
--   after a value: anywhere else SQLite takes the word for a name, and so does the frontend
-- argument: the two name the same columns and the same table, and = holds the same of its operands
--   in either order

CREATE TABLE schools (id INTEGER PRIMARY KEY, Virtual TEXT, name TEXT);
CREATE TABLE Match (id INTEGER PRIMARY KEY, Match INTEGER, home INTEGER REFERENCES schools (id));
SELECT Match.id, Virtual FROM schools s JOIN Match ON Match.home = s.id WHERE Virtual = 'F' AND Match > 1;
SELECT m.id, s."virtual" FROM schools s JOIN "match" m ON s.id = m.home WHERE m."match" > 1 AND 'F' = s."virtual";
