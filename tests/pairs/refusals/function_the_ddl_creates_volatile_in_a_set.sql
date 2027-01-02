-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #591: a function the DDL creates without IMMUTABLE or STABLE is volatile, and a call
--   of it was read as a function of its arguments, as a call of any function nothing knows is; cvc5
--   proved the pair
-- witness: t = {(1, 10, 1), (2, 20, 2)}: A runs its subquery once, before any row is written, and
--   leaves a = 30 in both rows; B calls f for each row, and a volatile function sees the rows its
--   statement has written so far, so it leaves a = 30 and a = 50
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE FUNCTION f() RETURNS bigint LANGUAGE sql AS 'SELECT sum(a) FROM t';
UPDATE t SET a = (SELECT f());
UPDATE t SET a = f();
