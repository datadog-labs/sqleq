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
-- origin: issue #316: the filter of a LEFT JOIN LATERAL item belongs to the ON, not to the WHERE, which
--   runs after the padding
-- witness: s = {(1, NULL)}; c is empty: A pads the row and its WHERE drops it, B returns (1, NULL)
CREATE TABLE s (id int PRIMARY KEY, k int);
CREATE TABLE c (sid int, chunk_id int, data text, k int);
SELECT s.id, x.data FROM s LEFT JOIN c x ON TRUE WHERE x.sid = s.id;
SELECT s.id, x.data FROM s LEFT JOIN LATERAL (SELECT c.data FROM c WHERE c.sid = s.id) x ON TRUE;
