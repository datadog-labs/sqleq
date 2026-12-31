-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: OPERATOR(pg_catalog.op) is the built-in operator a bare op is read as, at the precedence
--   Postgres gives every OPERATOR(..) (docs/SOUNDNESS.md, "An operator written by name"); the near
--   miss: the operator named is <=, and the bare one is <
-- witness: u = {(1, 1, 5)}, $1 = 5: A deletes the row, whose n is 5, and B keeps it
CREATE TABLE u (id bigint PRIMARY KEY, t_id bigint, n integer);
DELETE FROM ONLY u WHERE n OPERATOR(pg_catalog.<=) $1;
DELETE FROM ONLY u WHERE n < $1;
