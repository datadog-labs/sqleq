-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample-unordered
-- expect qed: no-proof
-- expect sqleq-solver: unsupported
-- expect cvc5: unsupported
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #415: a sort key the WHERE bounds and does not hold to one value still orders rows, and
--   stays in the slice
-- witness: job = {(1, 1, 'a', 2026-01-01, 'y'), (3, 2, 'a', 2025-01-01, 'z')} with $1 = 1: A returns id 3,
--   the earliest ready_at, and B returns id 1, the least tenant (PostgreSQL 17.11)
CREATE TABLE job (id bigint PRIMARY KEY, tenant int NOT NULL, queue text NOT NULL,
                  ready_at timestamptz NOT NULL, payload text);
SELECT id, payload FROM job WHERE tenant >= $1 ORDER BY ready_at LIMIT 1;
SELECT id, payload FROM job WHERE tenant >= $1 ORDER BY tenant, ready_at LIMIT 1;
