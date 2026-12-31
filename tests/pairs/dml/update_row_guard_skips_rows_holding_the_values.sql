-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a row IS DISTINCT FROM another where some field is distinct from its partner, and is
--   never NULL (docs/SOUNDNESS.md, "A row is not a scalar"); the guard of
--   update_guard_over_two_columns_of_a_wide_row.sql written as one comparison of two rows
-- argument: a row with id = $3 that the guard skips has a IS NOT DISTINCT FROM $1 and b IS NOT
--   DISTINCT FROM $2 already, so setting the two changes nothing
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text, c integer);
UPDATE t SET a = $1, b = $2 WHERE id = $3;
UPDATE t SET a = $1, b = $2 WHERE id = $3 AND (a, b) IS DISTINCT FROM ($1, $2);
