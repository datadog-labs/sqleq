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
-- origin: issue #316: a bare name in the filter that is not the table's is left to Postgres's scopes,
--   which the ON does not have, so the item is refused as before (docs/SOUNDNESS.md)
-- argument: sid is c's and id, which c does not have, is s's, so the item returns the rows of c the join
--   on that equality matches
CREATE TABLE s (id int PRIMARY KEY, k int);
CREATE TABLE c (sid int, chunk_id int, data text, k int);
SELECT s.id, x.data FROM s JOIN c x ON x.sid = s.id;
SELECT s.id, x.data FROM s JOIN LATERAL (SELECT c.data FROM c WHERE sid = id) x ON TRUE;
