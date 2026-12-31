-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: the refusal of an operator written OPERATOR(..) after a LIKE: Postgres gives the pattern
--   the operator, and the frontend's parser applies the operator to the match
--   (OPERATOR(pg_catalog.op) is the built-in operator a bare op is read as, at the precedence
--   Postgres gives every OPERATOR(..) (docs/SOUNDNESS.md, "An operator written by name"))
-- argument: an OPERATOR(..) binds tighter than LIKE, so the pattern of A is b || '', which B writes
--   with parentheses
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT id FROM t WHERE 'true' LIKE b OPERATOR(pg_catalog.||) '';
SELECT id FROM t WHERE 'true' LIKE (b || '');
