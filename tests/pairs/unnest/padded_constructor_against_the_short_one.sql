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
-- origin: a call of two ARRAY[..] has a row for each position of the longer (src/unnest.rs)
-- witness: any database: A returns 1 and NULL, B returns 1
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT u.a FROM unnest(ARRAY[1], ARRAY['x', 'y']) AS u (a, b);
SELECT u.a FROM unnest(ARRAY[1]) AS u (a);
