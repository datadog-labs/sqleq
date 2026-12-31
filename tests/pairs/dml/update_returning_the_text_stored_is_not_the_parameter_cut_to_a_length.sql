-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: two RETURNING lists that differ are each read as the query they are, over the rows the
--   statement returns from (docs/SOUNDNESS.md, "Two `RETURNING` lists that differ are two
--   queries"); the near miss: the cast to varchar(3) in B's list cuts the value, and the text
--   column holds it whole
-- witness: t = {(1, 10, 11, 'x')}, $1 = 1, $2 = 'abcd': both store 'abcd' in b; A returns 'abcd'
--   and B returns 'abc'
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c integer, b text);
UPDATE t SET b = $2 WHERE id = $1 RETURNING b;
UPDATE t SET b = $2 WHERE id = $1 RETURNING $2::varchar(3);
