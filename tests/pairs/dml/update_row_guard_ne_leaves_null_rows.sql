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
-- origin: the near miss of update_row_guard_skips_rows_holding_the_values.sql, and
--   update_guard_ne_leaves_null_rows.sql over two columns: a row <> is the negation of the row =,
--   which is unknown where a field is NULL and no other pair differs
-- witness: t = {(6, NULL, 'x', NULL)}, $1 = 1, $2 = 'x', $3 = 6: A stores 1 in a, and B leaves
--   NULL, since (NULL, 'x') <> (1, 'x') is unknown
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text, c integer);
UPDATE t SET a = $1, b = $2 WHERE id = $3;
UPDATE t SET a = $1, b = $2 WHERE id = $3 AND (a, b) <> ($1, $2);
