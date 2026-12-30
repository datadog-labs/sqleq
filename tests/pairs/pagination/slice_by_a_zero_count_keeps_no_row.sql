-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: unsupported
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a slice by a count no row changes, under keys that leave no two rows tied, has a term in
--   sqleq-cvc5 (docs/CVC5.md, "A row slice with no term"); the count is a parameter the filter
--   holds to 0
-- argument: where $1 is 0 the slice keeps no row, and where it is not A's filter keeps none
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT s.id FROM (SELECT id FROM t ORDER BY id LIMIT $1) AS s WHERE $1 = 0;
SELECT id FROM t WHERE false;
