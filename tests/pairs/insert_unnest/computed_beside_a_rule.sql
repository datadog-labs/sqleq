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
-- origin: #221: a computed VALUES cell is read only beside a DDL that declares no rule. The rule's
--   NEW.code_id is the cell again, evaluated after the row is in the table
-- witness: $1 = 1, $2 = 0, on an empty table: the cell is 0 where the row is inserted and 1 where the
--   rule reads it, so A leaves (1, 1); B leaves (1, 0) given the array {0}, and (1, 2) given {1}
CREATE TABLE items (id int PRIMARY KEY, code_id int);
CREATE RULE r AS ON INSERT TO items DO ALSO UPDATE items SET code_id = code_id + NEW.code_id WHERE id = NEW.id;
INSERT INTO items (id, code_id) VALUES ($1, (SELECT count(*)::int FROM items WHERE id <> $2));
INSERT INTO items (id, code_id) SELECT * FROM unnest($1::int[], $2::int[]);
