-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: PR #307 review: Postgres reads 'today' in a CHECK when the table is made, and the plan read it at the query
-- witness: a table made on day D holding a row dated D + 1, read on day D + 2: A returns nothing, B returns the row
CREATE TABLE t (id INTEGER PRIMARY KEY, d DATE NOT NULL CHECK (d > 'today'));
SELECT id FROM t WHERE d > 'today';
SELECT id FROM t;
