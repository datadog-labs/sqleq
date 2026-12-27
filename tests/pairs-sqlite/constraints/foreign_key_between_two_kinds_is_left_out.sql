-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect cvc5-bounded: unknown
-- cvc5-bound: 3
-- origin: SQLite compares the two columns of a FOREIGN KEY under the parent's affinity, so
--   between a string column and an integer one it is a conversion the plan has not got: the
--   reference is left out, and the plan says so
-- argument: SQLite takes a row of c only where p holds the number its pid reads as, so p is
--   empty only where c is

CREATE TABLE p (id INTEGER PRIMARY KEY);
CREATE TABLE c (id INTEGER PRIMARY KEY, pid TEXT NOT NULL REFERENCES p (id));
SELECT id FROM c WHERE EXISTS (SELECT 1 FROM p);
SELECT id FROM c;
