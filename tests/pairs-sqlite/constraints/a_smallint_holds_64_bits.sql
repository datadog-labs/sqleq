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
-- origin: every integer type is one of 64 bits to SQLite, where PostgreSQL holds a SMALLINT to
--   16
-- witness: n = {(1, 50000)}: SQLite stores it, A returns the row, B nothing

CREATE TABLE n (id INTEGER PRIMARY KEY, small SMALLINT);
SELECT id FROM n WHERE small > 40000;
SELECT id FROM n WHERE small > 40000 AND small < 0;
