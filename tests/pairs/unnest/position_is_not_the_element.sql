-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: no-tables
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: the position is the last column of a call WITH ORDINALITY and the element the first
--   (src/unnest.rs)
-- witness: $1 = {5}: A returns 1, B returns 5
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT n FROM unnest($1::bigint[]) WITH ORDINALITY AS u (x, n);
SELECT x FROM unnest($1::bigint[]) WITH ORDINALITY AS u (x, n);
