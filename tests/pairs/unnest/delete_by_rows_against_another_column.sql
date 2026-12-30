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
-- origin: a DELETE keyed by the rows of an array deletes by the column it names (src/unnest.rs)
-- witness: t = {(1, 1, 'x'), (3, 1, 'y')}, $1 = {1}: A deletes the row with id 1, B both rows
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
DELETE FROM t WHERE id IN (SELECT * FROM unnest($1::bigint[]));
DELETE FROM t WHERE a IN (SELECT * FROM unnest($1::bigint[]));
