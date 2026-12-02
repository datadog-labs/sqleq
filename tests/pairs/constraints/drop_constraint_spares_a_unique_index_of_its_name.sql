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
-- origin: PR #307 review: DROP CONSTRAINT pos took the unique index pos and kept the CHECK pos
-- witness: t = {(1, 0)}: A returns nothing, B returns 1
CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER NOT NULL, CONSTRAINT pos CHECK (a > 0));
CREATE UNIQUE INDEX pos ON t (a);
ALTER TABLE t DROP CONSTRAINT pos;
SELECT id FROM t WHERE a > 0;
SELECT id FROM t;
