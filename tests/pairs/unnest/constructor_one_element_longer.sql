-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: model
-- expect lean: unsupported
-- origin: the VALUES list of an ARRAY[..] has every element of it (src/unnest.rs)
-- witness: t = {(1, 3, 'x')}: A returns 1, B nothing
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT t.id FROM t WHERE t.a IN (SELECT * FROM unnest(ARRAY[1, 2, 3]));
SELECT t.id FROM t WHERE t.a IN (SELECT * FROM unnest(ARRAY[1, 2]));
