-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-tables
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a call over an ARRAY[..] and a parameter's array has rows that are neither known nor one
--   table's, and is refused (src/unnest.rs)
-- witness: $1 = {'a', 'b'}: A returns (1, 'a') and (2, 'b'), B returns (2, 'a') and (1, 'b')
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT x, y FROM unnest(ARRAY[1, 2], $1::text[]) AS u (x, y);
SELECT x, y FROM unnest(ARRAY[2, 1], $1::text[]) AS u (x, y);
