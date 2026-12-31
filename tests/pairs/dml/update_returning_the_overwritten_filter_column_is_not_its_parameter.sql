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
--   queries"); the near miss: the filter pinned a as it was, and the row left holds the 0 assigned
-- witness: t = {(1, 10, 11, 'x')}, $1 = 10: both store 0 in a; A returns 0 and B returns 10
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c integer, b text);
UPDATE t SET a = 0 WHERE a = $1 RETURNING a;
UPDATE t SET a = 0 WHERE a = $1 RETURNING $1::integer;
