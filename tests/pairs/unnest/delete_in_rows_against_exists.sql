-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: proved
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a DELETE keyed by the rows of an array, the shape of a batch delete (src/unnest.rs)
-- argument: a row's id is IN the call's rows exactly when some element equals it
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
DELETE FROM t WHERE id IN (SELECT * FROM unnest($1::bigint[]));
DELETE FROM t WHERE EXISTS (SELECT 1 FROM unnest($1::bigint[]) AS u (x) WHERE u.x = t.id);
