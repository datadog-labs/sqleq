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
-- origin: issue #591: an aggregate the DDL creates returns one row for many, and a call of it was
--   read as a value of each row; both provers proved the pair
-- witness: t = {(1, 10, 1), (2, 20, 2)}: A counts 1, the one row the aggregate returns; B counts 2
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE AGGREGATE total (integer) (SFUNC = int4pl, STYPE = integer, INITCOND = '0');
SELECT count(*) FROM (SELECT total(a) FROM t) AS s;
SELECT count(*) FROM t;
