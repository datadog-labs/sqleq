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
--   sqleq-cvc5 (docs/CVC5.md, "A row slice with no term"); the rows a DELETE removes, picked by a
--   slice
-- argument: where $1 is NULL the slice holds every id of t, so A deletes every row as B does, and
--   where it is not neither deletes a row
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
DELETE FROM t WHERE id IN (SELECT id FROM t ORDER BY id LIMIT $1) AND $1 IS NULL;
DELETE FROM t WHERE $1 IS NULL;
