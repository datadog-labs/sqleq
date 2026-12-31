-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a row IS DISTINCT FROM another where some field is distinct from its partner, and is
--   never NULL (docs/SOUNDNESS.md, "A row is not a scalar"); the near miss: two rows are distinct
--   where one field is, not only where every field is
-- witness: t = {(1, 1, 'x', 5)}, $1 = 1, $2 = 'y', $3 = 1: A stores 'y' in b, and B skips the row,
--   whose a is not distinct from $1, and leaves 'x'
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text, c integer);
UPDATE t SET a = $1, b = $2 WHERE id = $3 AND (a, b) IS DISTINCT FROM ($1, $2);
UPDATE t SET a = $1, b = $2 WHERE id = $3 AND a IS DISTINCT FROM $1 AND b IS DISTINCT FROM $2;
