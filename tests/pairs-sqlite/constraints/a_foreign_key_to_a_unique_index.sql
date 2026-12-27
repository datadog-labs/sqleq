-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: proved
-- expect cvc5-bounded: no-model
-- cvc5-bound: 3
-- origin: a FOREIGN KEY may point at the columns of a UNIQUE index created before its table, which
--   SQLite enforces as it does one to a key written in the table
-- argument: every row of c with a word names a row of p by it

CREATE TABLE p (id INTEGER PRIMARY KEY, w TEXT);
CREATE UNIQUE INDEX p_w ON p (w);
CREATE TABLE c (id INTEGER PRIMARY KEY, w TEXT REFERENCES p (w));
SELECT id FROM c WHERE w IS NOT NULL AND NOT EXISTS (SELECT 1 FROM p WHERE p.w = c.w);
SELECT id FROM c WHERE id IS NULL;
