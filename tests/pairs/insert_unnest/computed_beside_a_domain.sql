-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:parameter-misaligned
-- expect fuzz: not-comparable
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect sqlsolver-jvm: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- binding: gather-computed
-- origin: #221: a computed VALUES cell is read only beside a DDL that declares no domain. A cast to one
--   runs its CHECK, which here calls a function that writes a row
-- witness: $1 = 1, $2 = 2: A leaves (-1, NULL) and (1, 3) in items; B, given the arrays {1} and {3},
--   leaves (1, 3)
CREATE TABLE items (id int PRIMARY KEY, code_id int);
CREATE FUNCTION audited(int) RETURNS bool LANGUAGE sql AS $$ INSERT INTO items VALUES (-1, NULL) ON CONFLICT DO NOTHING; SELECT true $$;
CREATE DOMAIN d AS int CHECK (audited(VALUE));
INSERT INTO items (id, code_id) VALUES ($1, ($2 + 1)::d);
INSERT INTO items (id, code_id) SELECT * FROM unnest($1::int[], $2::int[]);
