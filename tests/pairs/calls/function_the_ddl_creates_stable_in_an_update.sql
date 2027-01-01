-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- origin: issue #591: a function the DDL creates STABLE is still read as a function of its
--   arguments. In a statement that writes it reads the rows as they were, as every scan of the
--   statement does (PostgreSQL 17.11 and 18.7: over t = {(1, 10, 1), (2, 20, 2)} both statements
--   leave b = 2 and b = 1, what the subquery the function stands for leaves)
-- argument: the two statements differ in how they spell one condition
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE FUNCTION n(integer) RETURNS integer LANGUAGE sql STABLE AS 'SELECT count(*)::integer FROM t WHERE a >= $1';
UPDATE t SET b = n(a) WHERE a > 0;
UPDATE t SET b = n(a) WHERE 0 < a;
