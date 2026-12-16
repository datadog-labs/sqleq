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
-- origin: issue #316: a LATERAL item after a comma has no ON to take its filter, and is refused as
--   before (docs/SOUNDNESS.md)
-- argument: the item returns the rows of c with the row's sid, which the join on that equality matches
CREATE TABLE s (id int PRIMARY KEY, k int);
CREATE TABLE c (sid int, chunk_id int, data text, k int);
SELECT s.id, x.data FROM s, LATERAL (SELECT c.data FROM c WHERE c.sid = s.id) x;
SELECT s.id, x.data FROM s JOIN c x ON x.sid = s.id;
