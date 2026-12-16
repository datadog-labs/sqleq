-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: model
-- expect lean: unsupported
-- origin: issue #316: a LATERAL item whose filter is not the other side's join condition
-- witness: s = {(1, NULL)}; c = {(1, 1, 'a', NULL)}: A matches the row of c and returns (1, 'a'), B's
--   filter drops it and returns no row
CREATE TABLE s (id int PRIMARY KEY, k int);
CREATE TABLE c (sid int, chunk_id int, data text, k int);
SELECT s.id, x.data FROM s JOIN c x ON x.sid = s.id AND x.chunk_id >= 1;
SELECT s.id, x.data FROM s JOIN LATERAL (SELECT c.data FROM c WHERE c.sid = s.id AND c.chunk_id > 1) x
  ON TRUE;
