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
--   queries"); the near miss: the filter bounds a from below and does not pin it
-- witness: t = {(2, 20, 20, 'y')}, $1 = 10: both delete the row; A returns 20 and B returns 10
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c integer, b text);
DELETE FROM t WHERE a >= $1 RETURNING a;
DELETE FROM t WHERE a >= $1 RETURNING $1::integer;
