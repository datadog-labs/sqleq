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
-- origin: issue #316: two LATERAL items in one join chain, the second filtering on a column of the first
-- argument: each item is the join on its filter, and the second filter names the first item, which is
--   earlier in the chain in both spellings
CREATE TABLE s (id int PRIMARY KEY, k int);
CREATE TABLE c (sid int, chunk_id int, data text, k int);
SELECT s.id, y.data FROM s JOIN c x ON x.sid = s.id JOIN c y ON y.chunk_id = x.chunk_id;
SELECT s.id, y.data FROM s JOIN LATERAL (SELECT c.chunk_id FROM c WHERE c.sid = s.id) x ON TRUE
  JOIN LATERAL (SELECT c.data FROM c WHERE c.chunk_id = x.chunk_id) y ON TRUE;
