-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect qed: proved-literal
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- origin: issue #316: a LATERAL subquery whose list is a lone * shows every column of its table under
--   its own name
-- argument: the item returns the rows of c with the row's sid, which the join on that equality matches
CREATE TABLE s (id int PRIMARY KEY, k int);
CREATE TABLE c (sid int, chunk_id int, data text, k int);
SELECT o.id, x.data FROM s o JOIN c x ON x.sid = o.id;
SELECT o.id, x.data FROM s o JOIN LATERAL (SELECT * FROM c WHERE c.sid = o.id) x ON TRUE;
