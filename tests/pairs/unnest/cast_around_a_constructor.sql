-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: proved
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: a cast around an ARRAY[..] converts each element (src/unnest.rs)
-- argument: ARRAY[1, 2]::text[] holds '1' and '2'
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT t.id FROM t WHERE t.b IN (SELECT u FROM unnest(ARRAY[1, 2]::text[]) AS u);
SELECT t.id FROM t WHERE t.b IN ('1', '2');
