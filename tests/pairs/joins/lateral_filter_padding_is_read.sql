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
-- origin: issue #316: an anti-join written over a LEFT JOIN LATERAL, which reads the padded row
-- argument: a row of s is padded exactly where no row of c has its id as chunk_id, in either spelling, and
--   the WHERE reads the same column of the padded row
CREATE TABLE s (id int PRIMARY KEY, k int);
CREATE TABLE c (sid int, chunk_id int, data text, k int);
SELECT s.id FROM s LEFT JOIN c x ON x.chunk_id = s.id WHERE x.sid IS NULL;
SELECT s.id FROM s LEFT JOIN LATERAL (SELECT c.sid FROM c WHERE c.chunk_id = s.id) x ON TRUE
  WHERE x.sid IS NULL;
