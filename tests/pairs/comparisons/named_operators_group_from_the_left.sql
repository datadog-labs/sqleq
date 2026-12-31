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
-- origin: OPERATOR(pg_catalog.op) is the built-in operator a bare op is read as, at the precedence
--   Postgres gives every OPERATOR(..) (docs/SOUNDNESS.md, "An operator written by name"): every
--   OPERATOR(..) has one precedence and groups from the left, so + written so is applied before *
--   written so
-- argument: A is (a + 1) * 2 by Postgres's grammar, which B writes with parentheses
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT a OPERATOR(pg_catalog.+) 1 OPERATOR(pg_catalog.*) 2 FROM t;
SELECT (a + 1) * 2 FROM t;
