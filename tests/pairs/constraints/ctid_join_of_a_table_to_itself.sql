-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- expect lean: unsupported
-- origin: `ctid` as the key of one heap: a row joins the row at its own place and no other
-- argument: s.ctid = t.ctid holds of one row s, t itself, so the join is t and s.b is t.b
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
SELECT a FROM t WHERE b = 1;
SELECT t.a FROM t JOIN t AS s ON t.ctid = s.ctid WHERE s.b = 1;
