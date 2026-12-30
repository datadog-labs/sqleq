-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive-gather
-- expect fuzz: not-comparable
-- expect qed: no-plan
-- expect sqleq-solver: proved-literal-gather
-- expect cvc5: proved-literal-gather
-- expect lean: proved-gather
-- catalog: inferred-seeded
-- binding: gather
-- origin: an INSERT without a column list whose rows are narrower than the table writes the
--   table's first columns, on both sides
-- argument: both sides store their rows in (a, b) and leave c to its default; under the gather
--   rule the arrays' elements row by row are the VALUES rows
CREATE TABLE w (a integer, b text, c boolean DEFAULT true);
INSERT INTO w VALUES ($1, $2), ($3, $4);
INSERT INTO w SELECT * FROM unnest($1::integer[], $2::text[]);
