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
--   names the table no other way"); OPERATOR(pg_catalog.op) is the built-in operator a bare op is
--   read as, at the precedence Postgres gives every OPERATOR(..) (docs/SOUNDNESS.md, "An operator
--   written by name"). The shape is the statement a foreign key's ON DELETE CASCADE runs on the
--   referencing table, as Postgres writes it, against the same written by hand
-- argument: both delete the rows of u itself whose t_id equals $1: the operator named in pg_catalog
--   is the one the bare = finds, and = is symmetric
CREATE TABLE u (id bigint PRIMARY KEY, t_id bigint, n integer);
DELETE FROM ONLY u WHERE $1 OPERATOR(pg_catalog.=) t_id;
DELETE FROM ONLY u WHERE t_id = $1;
