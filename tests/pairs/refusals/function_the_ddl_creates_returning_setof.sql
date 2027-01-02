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
-- origin: issue #591: a function the DDL creates RETURNS SETOF returns a row for each value, in a
--   select list too, and a call of it was read as one value; both provers proved the pair
-- witness: t = {(1, 10, 1)}: A counts 2, the two rows g returns for the one row of t; B counts 1
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE FUNCTION g() RETURNS SETOF integer LANGUAGE sql IMMUTABLE AS 'SELECT 1 UNION ALL SELECT 2';
SELECT count(*) FROM (SELECT g() FROM t) AS s;
SELECT count(*) FROM t;
