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
--   scalar"); the near miss: a NULL field after the pair that decides is never read
-- witness: t = {(2, 2, 'y', NULL)}, $1 = 3, $2 = 0: A returns 2, since 2 < 3 decides and c is not
--   read, and B returns nothing
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text, c integer);
SELECT id FROM t WHERE (a, c) < ($1, $2);
SELECT id FROM t WHERE (a, c) < ($1, $2) AND c IS NOT NULL;
