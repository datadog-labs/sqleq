-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: an UPDATE ... FROM whose SET reads its FROM list, in a binding, is refused, not
--   lowered (docs/SOUNDNESS.md, "A `WITH` binding that writes"): its assumption goals are
--   not carried to this shape
-- witness: t = {(1, 5, 1)}, u = {(1, 9)}: A returns (1, 9), what the UPDATE stores, and B
--   returns (1, 5), what the query around the binding still reads in t
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (k bigint PRIMARY KEY, x integer);
WITH w AS (UPDATE t SET a = u.x FROM u WHERE u.k = t.id RETURNING t.id, t.a) SELECT id, a FROM w;
WITH w AS (UPDATE t SET a = u.x FROM u WHERE u.k = t.id RETURNING t.id, t.a) SELECT w.id, t.a FROM w JOIN t ON t.id = w.id;
