-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: nondet-skip
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: a call that tells whether the transaction has written yet, beside a binding that
--   writes, is refused, not lowered (docs/SOUNDNESS.md, "A `WITH` binding that writes"):
--   txid_current_if_assigned() is NULL until the transaction writes
-- witness: t = {(1, 10, 1)}, each statement a transaction of its own: A returns false and B
--   returns true; both leave the table as it was
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (UPDATE t SET a = a WHERE b = 1 RETURNING id) SELECT txid_current_if_assigned() IS NULL FROM (SELECT count(*) AS c FROM w) AS s;
WITH w AS (UPDATE t SET a = a WHERE false RETURNING id) SELECT txid_current_if_assigned() IS NULL FROM (SELECT count(*) AS c FROM w) AS s;
