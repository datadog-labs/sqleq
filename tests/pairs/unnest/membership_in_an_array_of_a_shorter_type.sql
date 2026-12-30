-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: `= ANY` over an array is tied to the rows of unnest of that array under the same element
--   type, a modifier included (src/unnest.rs)
-- witness: t = {(1, 1, 'abc')}, $1 = {abcdef}: the cast to varchar(3)[] cuts the element to abc, so
--   A returns 1, and B returns no row
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT id FROM t WHERE b = ANY($1::varchar(3)[]);
SELECT id FROM t WHERE b IN (SELECT * FROM unnest($1::varchar[]));
