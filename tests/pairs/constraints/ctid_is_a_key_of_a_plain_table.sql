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
-- origin: `ctid` is the place of a row in its heap, and a scan of a table that is neither
--   partitioned nor inherited from reads one heap: no two of its rows share one
-- argument: two rows of t have two ctids, so no two rows of the left side are one row, and
--   DISTINCT removes none
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
SELECT ctid, a FROM t;
SELECT DISTINCT ctid, a FROM t;
