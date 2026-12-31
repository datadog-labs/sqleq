-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: SET (a, b) = (x, y) assigns each column the field at its place, every field read off the
--   row as it was (docs/SOUNDNESS.md, "A row assignment is the assignments of its fields")
-- argument: a takes c and c takes a + $1, both read off the row before the statement, on both sides
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text, c integer);
UPDATE t SET (a, c) = (c, a + $1) WHERE id = $2 RETURNING id, a, c;
UPDATE t SET a = c, c = a + $1 WHERE id = $2 RETURNING id, a, c;
