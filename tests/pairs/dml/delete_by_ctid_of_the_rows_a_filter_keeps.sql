-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- expect lean: unsupported
-- origin: the usual way to delete the rows a subquery picks, by their place: `ctid` is the key
--   of a table whose scans read one heap, and the subquery reads the rows as they were
-- argument: a row is at the ctid of a row the subquery keeps exactly when it is such a row, so
--   both delete the rows with a = 1 and b >= 2
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
DELETE FROM t WHERE a = 1 AND b >= 2;
DELETE FROM t WHERE ctid IN (SELECT ctid FROM t WHERE a = 1 AND b >= 2);
