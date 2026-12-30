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
-- origin: the elements are not a key of a call's table (src/unnest.rs)
-- witness: $1 = {1, 1}: A returns 1 twice, B once
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT x FROM unnest($1::integer[]) AS u (x);
SELECT DISTINCT x FROM unnest($1::integer[]) AS u (x);
