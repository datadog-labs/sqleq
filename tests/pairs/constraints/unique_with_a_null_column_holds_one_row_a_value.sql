-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5-bounded: no-model
-- cvc5-bound: 3
-- expect lean: unsupported
-- origin: issue #414: a UNIQUE over a column that may be NULL is no key, and reached no prover, so
--   sqleq-cvc5's models held one value of u twice; it now reaches sqleq-cvc5 as `unique`
-- argument: u is UNIQUE, so at most one row has u = 1, and DISTINCT removes nothing from at most
--   one row
CREATE TABLE t (id INTEGER PRIMARY KEY, u INTEGER UNIQUE, v INTEGER);
SELECT v FROM t WHERE u = 1;
SELECT DISTINCT v FROM t WHERE u = 1;
