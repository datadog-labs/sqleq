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
-- origin: #221: a computed VALUES cell is read only beside a DDL that declares no function. `c.audit` is
--   a call of audit(c), with no call written, and the function writes a row
-- witness: codes holds (1, 'x'), $1 = 1, $2 = 'x': A leaves (-1, NULL) and (1, 7) in items; B, given the
--   arrays {1} and {7}, leaves (1, 7)
CREATE TABLE codes (id int PRIMARY KEY, code text);
CREATE TABLE items (id int PRIMARY KEY, code_id int);
CREATE FUNCTION audit(codes) RETURNS int LANGUAGE sql AS $$ INSERT INTO items VALUES (-1, NULL) ON CONFLICT DO NOTHING; SELECT 7 $$;
INSERT INTO items (id, code_id) VALUES ($1, (SELECT c.audit FROM codes c WHERE c.code = $2));
INSERT INTO items (id, code_id) SELECT * FROM unnest($1::int[], $2::int[]);
