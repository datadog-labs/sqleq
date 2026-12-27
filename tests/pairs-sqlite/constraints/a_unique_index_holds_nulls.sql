-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: model
-- expect cvc5-bounded: model
-- cvc5-bound: 3
-- origin: a UNIQUE index holds any number of NULLs in its column: it is a key of the rows that
--   have none

CREATE TABLE word (id INTEGER PRIMARY KEY, spelling TEXT);
CREATE UNIQUE INDEX word_spelling ON word (spelling);
SELECT DISTINCT spelling FROM word;
SELECT spelling FROM word;
