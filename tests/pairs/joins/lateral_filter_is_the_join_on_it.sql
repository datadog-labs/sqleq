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
-- origin: issue #316: every LATERAL item was refused, though a subquery that only filters one table is
--   the join on its filter
-- argument: for each row of s the LATERAL item returns the rows of c on which its filter is true, which
--   are the rows the LEFT JOIN on that filter matches, and both pad a row of s with no match
CREATE TABLE s (id int PRIMARY KEY, chunk_ids int[]);
CREATE TABLE c (sid int, chunk_id int, data text);
SELECT s.id, x.data FROM s LEFT JOIN c x ON x.sid = s.id AND x.chunk_id = ANY (s.chunk_ids);
SELECT s.id, x.data FROM s LEFT JOIN LATERAL (SELECT c.sid, c.chunk_id, c.data FROM c
  WHERE c.sid = s.id AND c.chunk_id = ANY (s.chunk_ids)) x ON TRUE;
