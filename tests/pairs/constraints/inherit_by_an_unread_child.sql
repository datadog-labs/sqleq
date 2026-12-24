-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: #347. No operation was read of an `ALTER TABLE` on a table whose columns the reader had
--   stopped reading, here one made with `LIKE`, so its `INHERIT` left the parent its key
--   sqleq-cvc5's rows hold NULL in the key's column, which Postgres refuses: a candidate, not a
--   model (#462)
-- witness: p = {(1)}, c = {(1)}: A returns 1 once, B returns 1 twice
CREATE TABLE p (k INTEGER PRIMARY KEY);
CREATE TABLE c (LIKE p);
ALTER TABLE c INHERIT p;
SELECT DISTINCT k FROM p;
SELECT k FROM p;
