-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: no-tables
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: model
-- expect lean: unsupported
-- origin: the pair that pinned the refusal of WITH ORDINALITY (#68) until unnest of an ARRAY[..]
--   was read as its rows (src/unnest.rs); the refusal's pin is now over another table function
-- witness: any database: A returns (5, 1) and (7, 2), B returns (5, 5) and (7, 7)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT z.x, z.n FROM unnest(ARRAY[5, 7]) WITH ORDINALITY AS z (x, n);
SELECT z.x, z.x FROM unnest(ARRAY[5, 7]) WITH ORDINALITY AS z (x, n);
