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
--   scalar"); three fields, against the comparison written as one nested inside the other
-- argument: AND distributes over OR in three-valued logic too, so a = $1 AND (c < $2 OR (c = $2 AND
--   id <= $3)) is (a = $1 AND c < $2) OR (a = $1 AND c = $2 AND id <= $3), which with a < $1 is the
--   row comparison
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text, c integer);
DELETE FROM t WHERE (a, c, id) <= ($1, $2, $3);
DELETE FROM t WHERE a < $1 OR (a = $1 AND (c < $2 OR (c = $2 AND id <= $3)));
