-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: OPERATOR(pg_catalog.op) is the built-in operator a bare op is read as, at the precedence
--   Postgres gives every OPERATOR(..) (docs/SOUNDNESS.md, "An operator written by name")
-- argument: each operator named in pg_catalog is the one its bare spelling finds
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT id FROM t WHERE a OPERATOR(pg_catalog.=) $1 AND b OPERATOR(pg_catalog.<>) $2;
SELECT id FROM t WHERE a = $1 AND b <> $2;
