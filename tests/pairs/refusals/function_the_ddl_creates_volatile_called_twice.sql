-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: nondet-skip
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #591: two calls of a function the DDL creates volatile were one value to both
--   provers, which proved the pair. sqleq-fuzz does not test it: the function draws a random number,
--   as a pair that calls random() itself does
-- witness: t = {(1, 10, 1)}: A returns false, the two calls drawing two numbers; B returns true
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE FUNCTION r() RETURNS double precision LANGUAGE sql AS 'SELECT random()';
SELECT r() = r() FROM t;
SELECT true FROM t;
