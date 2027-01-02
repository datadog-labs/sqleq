-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: issue #591: a function the DDL creates IMMUTABLE is a function of its arguments, and
--   nothing more is read of it: its body is not, so no prover takes it for the expression it is
--   named after
-- witness: t = {(1, 10, 1)}: A returns 12, what the function computes; B returns 11
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE FUNCTION inc(integer) RETURNS integer LANGUAGE sql IMMUTABLE AS 'SELECT $1 + 2';
SELECT inc(a) FROM t;
SELECT a + 1 FROM t;
