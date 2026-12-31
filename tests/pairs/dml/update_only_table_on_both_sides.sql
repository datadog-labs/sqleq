-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: ONLY t is read where every reference to the table in the pair says it: the pair is then
--   over one relation, the rows of t itself (docs/SOUNDNESS.md, "`ONLY` is read where the pair
--   names the table no other way"): what the catalog says of t holds of its own rows, so its key's
--   NOT NULL is read
-- argument: id is the primary key of t, so no row of t itself has a NULL id, and the second
--   condition removes nothing
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
UPDATE ONLY t SET a = $2 WHERE id = $1;
UPDATE ONLY t AS x SET a = $2 WHERE x.id = $1 AND x.id IS NOT NULL;
