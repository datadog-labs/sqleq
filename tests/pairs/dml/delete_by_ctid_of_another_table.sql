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
-- origin: a ctid is a place in its own table's heap, and says nothing of a row of another
-- witness: t = {(1, 5, 2), (2, 5, 1)} in that order and u = {(7, 1)}, on PostgreSQL 17.11 and
--   18.7: A deletes the row with b = 1 and leaves id 1; B deletes the row at (0,1), where the
--   row of u is, and leaves id 2
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
CREATE TABLE u (id bigint PRIMARY KEY, b integer);
DELETE FROM t WHERE b = 1;
DELETE FROM t WHERE ctid IN (SELECT ctid FROM u WHERE b = 1);
