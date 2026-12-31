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
-- origin: the refusal of an operator written OPERATOR(..) whose right operand is, without
--   parentheses, an operator of the level Postgres gives every OPERATOR(..): the frontend's parser
--   reads b = ('x' || 'y') (OPERATOR(pg_catalog.op) is the built-in operator a bare op is read as,
--   at the precedence Postgres gives every OPERATOR(..) (docs/SOUNDNESS.md, "An operator written by
--   name"))
-- argument: Postgres groups the two operators from the left, so A is the text of b = 'x' with a y
--   after it, which B writes with parentheses
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT b OPERATOR(pg_catalog.=) 'x' || 'y' FROM t;
SELECT (b = 'x') || 'y' FROM t;
