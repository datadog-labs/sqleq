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
-- origin: SQLite enforces no length on a VARCHAR(n), where PostgreSQL refuses a longer string
-- witness: v = {(1, 'abc')}: SQLite stores it, A returns the row, B nothing

CREATE TABLE v (id INTEGER PRIMARY KEY, code VARCHAR(2));
SELECT id FROM v WHERE code = 'abc';
SELECT id FROM v WHERE code = 'abc' AND code <> 'abc';
