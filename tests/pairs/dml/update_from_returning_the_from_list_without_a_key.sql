-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: a RETURNING list that reads its statement's FROM list is read over the matches of the
--   join, under the assumption that no row of the target matches twice (docs/SOUNDNESS.md,
--   "An `UPDATE … FROM` whose `RETURNING` reads the `FROM` list"). Without a key the
--   assumption is not proved, and the pair is not decided, whatever the list reads
-- argument: w.k of a matching row is t.c, the same for every match, so both return the same rows
--   on every database; that no row matches twice does not hold, and is not proved
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c bigint, b text);
CREATE TABLE w (k bigint, x integer);
UPDATE t SET a = 0 FROM w WHERE w.k = t.c RETURNING t.id, w.k;
UPDATE t SET a = 0 FROM w WHERE t.c = w.k RETURNING t.id, w.k;
