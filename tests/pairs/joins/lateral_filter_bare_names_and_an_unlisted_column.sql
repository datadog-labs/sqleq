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
-- origin: issue #316: the filter's bare names are the table's where the DDL says the table has them, and
--   a column the filter reads and the list leaves out is carried to the ON under a reserved name
-- argument: sid and chunk_id are columns of c, the innermost table, so the item returns the rows of c the
--   LEFT JOIN on the two equalities matches
CREATE TABLE s (id int PRIMARY KEY, k int);
CREATE TABLE c (sid int, chunk_id int, data text, k int);
SELECT s.id, x.data FROM s LEFT JOIN c x ON x.sid = s.id AND x.chunk_id = $1;
SELECT s.id, x.data FROM s LEFT JOIN LATERAL (SELECT data FROM c WHERE sid = s.id AND chunk_id = $1) x ON TRUE;
