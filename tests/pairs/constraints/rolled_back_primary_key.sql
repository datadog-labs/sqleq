-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: error
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: model
-- expect lean: unsupported
-- origin: #349. The DDL's transaction statements were not read, so a key added in a transaction
--   that was rolled back was a key of the table
-- witness: p = {(1), (1)}: the table has no key, so A returns 1 once and B twice
CREATE TABLE p (k INTEGER NOT NULL);
BEGIN;
ALTER TABLE p ADD PRIMARY KEY (k);
ROLLBACK;
SELECT DISTINCT k FROM p;
SELECT k FROM p;
