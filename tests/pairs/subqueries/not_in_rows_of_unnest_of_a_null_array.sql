-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: issue #315: the rows of unnest are read as one array, and that array is never NULL. Read as
--   NULL of a NULL argument, NOT IN over it would keep no row of a NULL array, and this pair would
--   be proved
-- witness: t = {(1, 'x', NULL)}: unnest of NULL returns no row and NOT IN over none is true, so A
--   returns 1 and B nothing
CREATE TABLE t (id int PRIMARY KEY, name text, tags text[]);
SELECT id FROM t WHERE name NOT IN (SELECT unnest(tags));
SELECT id FROM t WHERE name NOT IN (SELECT unnest(tags)) AND tags IS NOT NULL;
