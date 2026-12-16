-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #316: a column the filter reads and the list leaves out is not carried where the query
--   reads the item whole, which would show it; the item is refused as before (docs/SOUNDNESS.md)
-- argument: the item shows data alone, of the rows of c with the row's sid, so * is the columns of s and
--   then data, over the rows of the join on that equality
CREATE TABLE s (id int PRIMARY KEY, k int);
CREATE TABLE c (sid int, chunk_id int, data text, k int);
SELECT s.id, s.k, x.data FROM s JOIN c x ON x.sid = s.id;
SELECT * FROM s JOIN LATERAL (SELECT c.data FROM c WHERE c.sid = s.id) x ON TRUE;
