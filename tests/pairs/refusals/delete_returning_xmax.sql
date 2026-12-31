-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: not-comparable
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #576: a DELETE stamps `xmax`, `cmin` and `cmax` on the row it removes before its
--   RETURNING reads the row, so the three are its own transaction and command and not what the
--   table held. `ctid` and `xmin` are, and stay readable (dml/delete_returning_ctid_and_xmin.sql)
-- argument: one statement, its comparison written two ways; run in one transaction over one table
--   the two return the same rows
CREATE TABLE t (id bigint PRIMARY KEY, a integer);
DELETE FROM t WHERE a > 0 RETURNING id, xmax;
DELETE FROM t WHERE 0 < a RETURNING id, xmax;
