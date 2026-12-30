-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: an UPDATE's WHERE under a NOT: `= ANY` there stays the array's (src/unnest.rs)
-- witness: t = {(1, 1, 'x')}, $1 = NULL: A updates no row and B updates the one
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
UPDATE t SET b = 'k' WHERE NOT (id = ANY($1::bigint[]));
UPDATE t SET b = 'k' WHERE id NOT IN (SELECT x FROM unnest($1::bigint[]) AS u (x));
