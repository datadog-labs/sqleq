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
--   scalar"); each pair is compared as two scalars are, a string under its collation
-- argument: (b, id) > ($1, $2) holds where b > $1, or b = $1 and id > $2, each comparison the one
--   the written-out form makes
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text, c integer);
SELECT id FROM t WHERE (b, id) > ($1, $2);
SELECT id FROM t WHERE b > $1 OR (b = $1 AND id > $2);
