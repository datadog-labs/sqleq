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
--   never NULL (docs/SOUNDNESS.md, "A row is not a scalar"); the near miss: a row = is unknown
--   where a field is NULL, and two NULL fields are not distinct
-- witness: t = {(4, NULL, NULL, 1)}, $1 = NULL, $2 = NULL: A returns 4, and B returns nothing
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text, c integer);
SELECT id FROM t WHERE (a, b) IS NOT DISTINCT FROM ($1, $2);
SELECT id FROM t WHERE (a, b) = ($1, $2);
