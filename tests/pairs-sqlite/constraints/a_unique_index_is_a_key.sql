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
-- origin: a UNIQUE index over columns of a table is a key of the table, as a UNIQUE constraint is,
--   and holds any number of NULLs
-- argument: no two rows of word have one spelling that is not NULL

CREATE TABLE word (id INTEGER PRIMARY KEY, spelling TEXT);
CREATE UNIQUE INDEX IF NOT EXISTS word_spelling ON word (spelling DESC);
SELECT DISTINCT spelling FROM word WHERE spelling IS NOT NULL;
SELECT spelling FROM word WHERE spelling IS NOT NULL;
