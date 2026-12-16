-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect qed: proved-literal
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #415, shape 2: a sort key after a key of the table never decides, and made the two slices
--   two Sort nodes
-- argument: id is the primary key, so no two rows tie on it and ready_at is never asked: both sides take
--   the first ten rows by id
CREATE TABLE job (id bigint PRIMARY KEY, tenant int NOT NULL, queue text NOT NULL,
                  ready_at timestamptz NOT NULL, payload text);
SELECT id, payload FROM job WHERE tenant = $1 ORDER BY id LIMIT 10;
SELECT id, payload FROM job WHERE tenant = $1 ORDER BY id, ready_at LIMIT 10;
