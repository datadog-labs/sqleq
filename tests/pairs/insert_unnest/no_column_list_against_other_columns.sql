-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit-gather
-- expect fuzz: not-comparable
-- expect qed: no-plan
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- binding: gather
-- origin: an INSERT without a column list implies the table's first columns (a, b), which are not
--   the other side's (a, c)
-- witness: $1 = 1, $2 = 'x': A stores (1, 'x', NULL); B, given arrays [1] and ['x'] for (a, c),
--   stores (1, NULL, 'x')
CREATE TABLE w (a integer, b text, c text);
INSERT INTO w VALUES ($1, $2);
INSERT INTO w (a, c) SELECT * FROM unnest($1::integer[], $2::text[]);
