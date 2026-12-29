-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #520: the same in a statement that writes, where the two sides are compared by the rows they leave
-- argument: with $1 = '%' the first statement deletes every row, sku being NOT NULL, and the second deletes none
CREATE TABLE items (id int PRIMARY KEY, sku text NOT NULL, qty int NOT NULL);
DELETE FROM items WHERE sku LIKE $1;
DELETE FROM items WHERE sku = $1;
