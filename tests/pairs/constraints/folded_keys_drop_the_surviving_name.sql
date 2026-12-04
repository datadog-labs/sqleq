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
-- origin: #345. Of two named key declarations of one `CREATE TABLE` over the same columns Postgres
--   makes one constraint, the primary key under its own name, and none named `u`. Read as two keys,
--   the drop of `pk` left the one read off `u`
-- witness: p = {(1), (1)}: the table has no key left, so A returns 1 once and B twice
CREATE TABLE p (k INTEGER NOT NULL, CONSTRAINT pk PRIMARY KEY (k), CONSTRAINT u UNIQUE (k));
ALTER TABLE p DROP CONSTRAINT pk;
SELECT DISTINCT k FROM p;
SELECT k FROM p;
