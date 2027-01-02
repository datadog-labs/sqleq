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
-- origin: a scan of a partitioned table reads one heap for each partition, and a place in one
--   is a place in the other, so `ctid` is no key of it
-- witness: p = {(10, 1), (20, 2)}, one row in each partition and each the first of its heap, on
--   PostgreSQL 17.11 and 18.7: A returns (0,1) twice, B returns it once
CREATE TABLE p (id bigint, a integer) PARTITION BY LIST (a);
CREATE TABLE p1 PARTITION OF p FOR VALUES IN (1);
CREATE TABLE p2 PARTITION OF p FOR VALUES IN (2);
SELECT ctid FROM p;
SELECT DISTINCT ctid FROM p;
