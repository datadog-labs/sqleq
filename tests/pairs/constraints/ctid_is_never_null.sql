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
-- origin: `ctid` of a table the DDL creates is never NULL, so a membership test against it is
--   never unknown for want of a value
-- argument: every row has a ctid, so count(ctid) counts every row
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
SELECT count(*) FROM t;
SELECT count(ctid) FROM t;
