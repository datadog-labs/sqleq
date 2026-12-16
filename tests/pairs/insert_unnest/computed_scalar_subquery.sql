-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: refuse:parameter-misaligned
-- expect fuzz: not-comparable
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect sqlsolver-jvm: no-plan
-- expect cvc5: no-plan
-- expect lean: proved-gather-computed
-- binding: gather-computed
-- origin: #221: a VALUES cell that is a scalar subquery over another table, beside a literal cell

-- The unnest side's second array is what each subquery found in the statement's snapshot, NULL
-- where it found no row. Its third is the literal, once per row.
CREATE TABLE codes (id int PRIMARY KEY, code text NOT NULL UNIQUE);
CREATE TABLE items (id int PRIMARY KEY, code_id int, label text);
INSERT INTO items (id, code_id, label) VALUES ($1, (SELECT id FROM codes WHERE code = $2 LIMIT $3), 'new'), ($4, (SELECT id FROM codes WHERE code = $5 LIMIT $6), 'new');
INSERT INTO items (id, code_id, label) SELECT * FROM unnest($1::int[], $2::int[], $3::text[]);
