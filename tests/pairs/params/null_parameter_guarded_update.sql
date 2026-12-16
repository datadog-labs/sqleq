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
-- catalog: inferred-seeded
-- origin: issue #382: a guard on the parameter of an UPDATE, which stores a NULL on one side and nothing on the
--   other
-- witness: t = {(1, 0, 'old')}, $1 = NULL, $2 = 1: A sets note to NULL, B leaves it 'old'
CREATE TABLE t (id int PRIMARY KEY, n int NOT NULL DEFAULT 0, note text);
UPDATE t SET note = $1 WHERE id = $2;
UPDATE t SET note = $1 WHERE id = $2 AND $1 IS NOT NULL;
