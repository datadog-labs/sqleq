-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: error
-- expect qed: proved
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- origin: #349, the control. A key added in a transaction that was committed is a key of the table,
--   and the `ROLLBACK` after it, outside any transaction, undoes nothing
-- argument: k is the primary key of p, so no two rows agree on it and DISTINCT removes nothing
CREATE TABLE p (k INTEGER NOT NULL);
BEGIN;
ALTER TABLE p ADD PRIMARY KEY (k);
COMMIT;
ROLLBACK;
SELECT DISTINCT k FROM p;
SELECT k FROM p;
