-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample-unordered
-- expect qed: proved-unordered
-- expect sqleq-solver: proved-unordered
-- expect cvc5: proved-unordered
-- expect lean: unsupported
-- origin: issue #415, shape 1 with a literal: the pinned key stands second, descending, and the slice has
--   an offset
-- argument: every row the slice reads has queue 'a', so the key orders nothing in either direction, and
--   both sides skip two rows and take five by ready_at, then id
CREATE TABLE job (id bigint PRIMARY KEY, tenant int NOT NULL, queue text NOT NULL,
                  ready_at timestamptz NOT NULL, payload text);
SELECT id, payload FROM job WHERE queue = 'a' ORDER BY ready_at, id LIMIT 5 OFFSET 2;
SELECT id, payload FROM job WHERE 'a' = queue ORDER BY ready_at, queue DESC, id LIMIT 5 OFFSET 2;
