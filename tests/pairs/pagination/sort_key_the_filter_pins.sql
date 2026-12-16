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
-- origin: issue #415, shape 1: two slices whose sort keys differ only in columns the WHERE holds to one
--   value lowered to two Sort nodes, which no prover matched
-- argument: every row the slice reads has the one tenant and the one queue, so sorting by them first
--   orders nothing, and both sides take the first ten rows by ready_at, then id
CREATE TABLE job (id bigint PRIMARY KEY, tenant int NOT NULL, queue text NOT NULL,
                  ready_at timestamptz NOT NULL, payload text);
SELECT id, payload FROM job WHERE tenant = $1 AND queue = $2 ORDER BY ready_at, id LIMIT 10;
SELECT id, payload FROM job WHERE tenant = $1 AND queue = $2 ORDER BY tenant, queue, ready_at, id LIMIT 10;
