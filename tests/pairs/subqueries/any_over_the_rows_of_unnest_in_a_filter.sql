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
-- origin: issue #315: = ANY (SELECT unnest(A)) is IN (SELECT unnest(A)) under another spelling, and
--   was refused where the IN was read
-- argument: the two differ only over a NULL array, FALSE against NULL, and a WHERE keeps a row for
--   neither. Postgres 17 returns id 5 for both on t = {(4, 'x', NULL), (5, 'x', '{x,y}'),
--   (6, 'x', '{y}'), (7, 'x', '{y,NULL}'), (8, NULL, '{x}'), (9, 'x', '{}'), (1, 'x', '{x}')}
CREATE TABLE t (id int PRIMARY KEY, name text, tags text[]);
SELECT id FROM t WHERE name = ANY (SELECT unnest(tags)) AND id > 3;
SELECT id FROM t WHERE id > 3 AND name = ANY(tags);
