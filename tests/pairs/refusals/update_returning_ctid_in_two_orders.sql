-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: not-comparable
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #576: the new row versions land in the order the rows are updated in, which the
--   join on the right takes from its ordered subquery. The rows stored and the rows matched are
--   the same on both sides, and the list is the same, so the pair was proved
-- witness: t = {(1, 1), (2, 2), (3, 3)} in that order, on PostgreSQL 17.11 and 18.7: both store
--   a = 0 in all three; A returns (1, '(0,4)'), (2, '(0,5)'), (3, '(0,6)') and B returns
--   (3, '(0,4)'), (2, '(0,5)'), (1, '(0,6)')
CREATE TABLE t (id bigint PRIMARY KEY, a integer);
UPDATE t SET a = 0 RETURNING id, ctid;
UPDATE t SET a = 0 FROM (SELECT id FROM t ORDER BY id DESC) AS s WHERE s.id = t.id RETURNING t.id, t.ctid;
