-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #369: public.p and a bare p are one table to Postgres, which skips the CREATE
--   TABLE IF NOT EXISTS, and were two to the reader, which read the second one with its key
-- witness: p = {(7), (7)}: A yields 7 once, B twice
CREATE TABLE public.p (id INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS p (id INTEGER PRIMARY KEY);
SELECT DISTINCT id FROM p;
SELECT id FROM p;
