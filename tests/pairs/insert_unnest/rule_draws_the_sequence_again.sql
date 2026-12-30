-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:parameter-misaligned
-- expect fuzz: nondet-skip
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- binding: gather-generated
-- origin: #431: a rule on the target rewrites the INSERT, and its NEW.id is the cell's expression,
--   not the value the row got. sqleq-lean proved the pair, since CREATE RULE parses and the target
--   then counted as read in full
-- witness: $1 = 7, $2 = 'x', on an empty table and a new sequence: A draws 1 for the row and 2 where
--   the rule reads NEW.id, and leaves (1, 2, 'x'); B, given the id A stored ({1}, {7}, {x}),
--   leaves (1, 1, 'x')
CREATE SEQUENCE s;
CREATE TABLE items (id int PRIMARY KEY, code_id int, label text);
CREATE RULE r AS ON INSERT TO items DO ALSO UPDATE items SET code_id = NEW.id WHERE label = NEW.label;
INSERT INTO items (id, code_id, label) VALUES (nextval('s'), $1, $2);
INSERT INTO items (id, code_id, label) SELECT * FROM unnest($1::int[], $2::int[], $3::text[]);
