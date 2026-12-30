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
-- origin: WITH ORDINALITY's column is the row's position in the array (src/unnest.rs)
-- witness: $1 = {1, 2}: A returns 1, B returns 2
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT x FROM unnest($1::integer[]) WITH ORDINALITY AS u (x, n) WHERE n = 1;
SELECT x FROM unnest($1::integer[]) WITH ORDINALITY AS u (x, n) WHERE n = 2;
