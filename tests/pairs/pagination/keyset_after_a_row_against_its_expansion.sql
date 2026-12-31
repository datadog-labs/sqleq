-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a row ordering reads the fields from the left and is decided by the first pair that is
--   not two equal values, NULL where one of that pair is (docs/SOUNDNESS.md, "A row is not a
--   scalar"); the rows after a place in a keyset, written as one comparison of two rows and written
--   out
-- argument: (a, id) > ($1, $2) holds where a > $1, or a = $1 and id > $2, and is NULL or false with
--   the written-out form everywhere else; both sides then take the same slice
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text, c integer);
SELECT id, a FROM t WHERE (a, id) > ($1, $2) ORDER BY a, id LIMIT 3;
SELECT id, a FROM t WHERE a > $1 OR (a = $1 AND id > $2) ORDER BY a, id LIMIT 3;
