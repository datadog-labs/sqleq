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
-- origin: a row IS DISTINCT FROM another where some field is distinct from its partner, and is
--   never NULL (docs/SOUNDNESS.md, "A row is not a scalar")
-- argument: the two rows are distinct exactly where a is distinct from $1 or b is distinct from $2
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text, c integer);
UPDATE t SET a = $1, b = $2 WHERE id = $3 AND (a, b) IS DISTINCT FROM ($1, $2);
UPDATE t SET a = $1, b = $2 WHERE id = $3 AND (a IS DISTINCT FROM $1 OR b IS DISTINCT FROM $2);
