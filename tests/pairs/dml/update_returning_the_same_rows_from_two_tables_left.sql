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
-- origin: two RETURNING lists that differ are each read as the query they are, over the rows the
--   statement returns from (docs/SOUNDNESS.md, "Two `RETURNING` lists that differ are two
--   queries"). A pair of two goals of which the second holds: the two return the same rows, and a
--   prover that answers the goals one by one must not call the pair proved on that one
-- witness: t = {(1, 10, 11, 'x')}, $1 = 1: both return (1); A leaves a = 1 and B leaves a = 2
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c integer, b text);
UPDATE t SET a = 1 WHERE id = $1 RETURNING id;
UPDATE t SET a = 2 WHERE id = $1 RETURNING $1::bigint;
