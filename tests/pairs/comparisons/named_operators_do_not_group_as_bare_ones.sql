-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: model
-- expect lean: unsupported
-- origin: OPERATOR(pg_catalog.op) is the built-in operator a bare op is read as, at the precedence
--   Postgres gives every OPERATOR(..) (docs/SOUNDNESS.md, "An operator written by name"); the near
--   miss of named_operators_group_from_the_left.sql: the bare * binds tighter than the bare +
-- witness: t = {(5, 1, 'xy')}: A is (1 + 1) * 2 = 4, and B is 1 + (1 * 2) = 3
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT a OPERATOR(pg_catalog.+) 1 OPERATOR(pg_catalog.*) 2 FROM t;
SELECT a + 1 * 2 FROM t;
