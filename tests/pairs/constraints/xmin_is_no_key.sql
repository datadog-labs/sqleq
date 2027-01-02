-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: unsupported
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: the neighbour of `ctid` that stays as it was: the rows one statement writes share an
--   `xmin`, which is the transaction that wrote them
-- witness: t = {(1, 5, 1), (2, 5, 2)} written by one INSERT, on PostgreSQL 17.11 and 18.7: A
--   returns two rows, B returns one
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
SELECT xmin, a FROM t;
SELECT DISTINCT xmin, a FROM t;
