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
-- origin: the position of an element of an ARRAY[..] is where it is written (src/unnest.rs)
-- witness: any database: A returns (1, 1) and (2, 2), B returns (2, 1) and (1, 2)
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT u.x, u.n FROM unnest(ARRAY[1, 2]) WITH ORDINALITY AS u (x, n);
SELECT u.x, u.n FROM unnest(ARRAY[2, 1]) WITH ORDINALITY AS u (x, n);
