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
-- origin: a row ordering reads the fields from the left and is decided by the first pair that is
--   not two equal values, NULL where one of that pair is (docs/SOUNDNESS.md, "A row is not a
--   scalar")
-- argument: (a, id) >= ($1, $2) is true exactly where a > $1, or a = $1 and id >= $2; B is true
--   exactly there too, since a >= $1 with a > $1 false leaves a = $1, and a filter keeps the rows
--   where its condition is true
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text, c integer);
SELECT id FROM t WHERE (a, id) >= ($1, $2);
SELECT id FROM t WHERE a >= $1 AND (a > $1 OR id >= $2);
