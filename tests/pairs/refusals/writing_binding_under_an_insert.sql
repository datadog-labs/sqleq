-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: an INSERT under a binding that writes is refused, not lowered (docs/SOUNDNESS.md,
--   "Several statements that write"): the rows an INSERT adds are no goal the reduction states
--   beside another table's. The refusal costs this pair its proof
-- argument: the two INSERTs name the same columns, in the order the table declares them, and
--   the filter of the second is true
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING id, a) INSERT INTO u SELECT id, a FROM w;
WITH w AS (DELETE FROM t WHERE b = 1 RETURNING id, a) INSERT INTO u (k, x) SELECT id, a FROM w WHERE true;
