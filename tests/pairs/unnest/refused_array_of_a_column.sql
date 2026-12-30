-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: unnest of an array that names a column is another array for each row, and is refused
--   (src/unnest.rs, docs/SOUNDNESS.md)
-- witness: t = {(1, {NULL})}: A returns NULL, B nothing
CREATE TABLE t (id bigint PRIMARY KEY, tags integer[]);
SELECT u.x FROM t, unnest(t.tags) AS u (x);
SELECT u.x FROM t, unnest(t.tags) AS u (x) WHERE u.x IS NOT NULL;
