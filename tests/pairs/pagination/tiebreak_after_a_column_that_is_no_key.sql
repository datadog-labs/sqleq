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
-- origin: issue #415: a tiebreak added after a column that is no key is not a key that orders nothing:
--   the slice with it is one of the answers the slice without it may give
-- witness: job = {(2, 1, 'a', 2026-01-01, 'x'), (1, 1, 'a', 2026-01-01, 'y')}, inserted in that order: the
--   two rows tie on ready_at, PostgreSQL 17.11 keeps the first inserted in A and returns id 2, and B
--   returns id 1
CREATE TABLE job (id bigint PRIMARY KEY, tenant int NOT NULL, queue text NOT NULL,
                  ready_at timestamptz NOT NULL, payload text);
SELECT id, payload FROM job ORDER BY ready_at LIMIT 1;
SELECT id, payload FROM job ORDER BY ready_at, id LIMIT 1;
