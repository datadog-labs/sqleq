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
-- origin: issue #576: `xmin` of a row an UPDATE writes is the transaction that wrote it, which no
--   row that is compared holds. The refusal is for what the list reads, whatever the pair is
-- argument: one statement, its comparison written two ways; run in one transaction over one table
--   the two return the same rows
CREATE TABLE t (id bigint PRIMARY KEY, a integer);
UPDATE t SET a = 0 WHERE a > 0 RETURNING id, xmin;
UPDATE t SET a = 0 WHERE 0 < a RETURNING id, xmin;
