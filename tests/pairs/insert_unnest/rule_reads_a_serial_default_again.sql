-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:parameter-misaligned
-- expect fuzz: not-comparable
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- binding: gather-generated
-- origin: #431: the same rule beside a DEFAULT cell of a serial column: NEW.id is the column's
--   default, drawn a second time
-- witness: $1 = 7, $2 = 'x', on an empty table: A draws 1 for the row and 2 where the rule reads
--   NEW.id, and leaves (1, 2, 'x'); B, given the id A stored ({1}, {7}, {x}), leaves (1, 1, 'x')
CREATE TABLE items (id serial PRIMARY KEY, code_id int, label text);
CREATE RULE r AS ON INSERT TO items DO ALSO UPDATE items SET code_id = NEW.id WHERE label = NEW.label;
INSERT INTO items (id, code_id, label) VALUES (DEFAULT, $1, $2);
INSERT INTO items (id, code_id, label) SELECT * FROM unnest($1::int[], $2::int[], $3::text[]);
