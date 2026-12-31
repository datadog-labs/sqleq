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
-- origin: the same way to delete rows over a partitioned table, where two rows of two
--   partitions may be at one ctid: the row a filter keeps and a row it does not
-- witness: p = {(1), (2)}, one row in each partition and each the first of its heap, on
--   PostgreSQL 17.11 and 18.7: A leaves (2), B leaves nothing
CREATE TABLE p (a integer) PARTITION BY LIST (a);
CREATE TABLE p1 PARTITION OF p FOR VALUES IN (1);
CREATE TABLE p2 PARTITION OF p FOR VALUES IN (2);
DELETE FROM p WHERE a = 1;
DELETE FROM p WHERE ctid IN (SELECT ctid FROM p WHERE a = 1);
