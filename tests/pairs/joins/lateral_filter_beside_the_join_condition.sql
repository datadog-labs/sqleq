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
-- origin: issue #316: the filter joins the join's own condition, which is not always TRUE
-- argument: a row of c is kept where the item's filter and the join's condition are both true, in either
--   spelling
CREATE TABLE s (id int PRIMARY KEY, k int);
CREATE TABLE c (sid int, chunk_id int, data text, k int);
SELECT s.id, x.data FROM s LEFT JOIN c x ON x.sid = s.id AND x.chunk_id > 0;
SELECT s.id, x.data FROM s LEFT JOIN LATERAL (SELECT c.chunk_id, c.data FROM c WHERE c.sid = s.id) x
  ON x.chunk_id > 0;
