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
-- origin: #349. A `ROLLBACK TO` undoes what follows its savepoint, here the unique index, though
--   the transaction is committed
-- witness: p = {(1), (1)}: the table has no key, so A returns 1 once and B twice
CREATE TABLE p (k INTEGER NOT NULL);
BEGIN;
SAVEPOINT s;
CREATE UNIQUE INDEX p_k ON p (k);
ROLLBACK TO SAVEPOINT s;
COMMIT;
SELECT DISTINCT k FROM p;
SELECT k FROM p;
