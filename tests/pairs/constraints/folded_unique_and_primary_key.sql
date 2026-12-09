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
-- origin: #345. Postgres makes one constraint of two key declarations of one `CREATE TABLE` over
--   the same columns, here a primary key named `u`. Read as two keys, the drop of `u` left the other
-- witness: p = {(1), (1)}: the table has no key left, so A returns 1 once and B twice
CREATE TABLE p (k INTEGER NOT NULL, CONSTRAINT u UNIQUE (k), PRIMARY KEY (k));
ALTER TABLE p DROP CONSTRAINT u;
SELECT DISTINCT k FROM p;
SELECT k FROM p;
