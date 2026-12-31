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
-- origin: a row ordering reads the fields from the left and is decided by the first pair that is
--   not two equal values, NULL where one of that pair is (docs/SOUNDNESS.md, "A row is not a
--   scalar"); the near miss: it is not the comparison of each pair of fields, which row = is
-- witness: t = {(2, 2, 'y', NULL)}, $1 = 1, $2 = 5: A returns 2, since 2 > 1 decides, and B returns
--   nothing, since 2 > 5 is false
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text, c integer);
SELECT id FROM t WHERE (a, id) > ($1, $2);
SELECT id FROM t WHERE a > $1 AND id > $2;
