-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: unsupported
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a slice by a count no row changes, under keys that leave no two rows tied, has a term in
--   sqleq-cvc5 (docs/CVC5.md, "A row slice with no term"); the count is computed from a parameter
-- witness: t = {(1, 1, 'x'), (2, 2, 'y')}, $1 = 1: A returns 1, B returns 1 and 2
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT s.id FROM (SELECT id FROM t ORDER BY id LIMIT $1) AS s WHERE s.id > 0;
SELECT s.id FROM (SELECT id FROM t ORDER BY id LIMIT $1 + 1) AS s WHERE s.id > 0;
