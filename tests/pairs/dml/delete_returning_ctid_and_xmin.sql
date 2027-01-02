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
-- origin: issue #576, the neighbour that stays: a DELETE returns the row as the table held it,
--   so its `ctid` and `xmin` are values of a row both sides delete
-- argument: a is NULL or it is not, so `a > 0 OR a <= 0` is `a IS NOT NULL`; the two delete the
--   same rows and return the same list of them
CREATE TABLE t (id bigint PRIMARY KEY, a integer);
DELETE FROM t WHERE a > 0 OR a <= 0 RETURNING id, ctid, xmin;
DELETE FROM t WHERE a IS NOT NULL RETURNING id, ctid, xmin;
