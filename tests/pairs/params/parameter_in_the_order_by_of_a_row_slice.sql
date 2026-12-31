-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: nondet-skip
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #582: the ORDER BY of a subquery that takes a row slice is read, and lowered
--   with the rest
-- argument: a < $1 is $1 > a, and the subquery is one text in both statements, typed after the
--   comparison in neither
CREATE TABLE t (id bigint PRIMARY KEY, a integer, n numeric);
SELECT a FROM t WHERE a IN (SELECT a FROM t ORDER BY a < $1 LIMIT 1) AND a < $1;
SELECT a FROM t WHERE a IN (SELECT a FROM t ORDER BY a < $1 LIMIT 1) AND $1 > a;
