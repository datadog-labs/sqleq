-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #374: DROP TABLE ... CASCADE dropped the reference fk0 and the reader kept its
--   name, so that the key later named fk0 and dropped again left customers a key, and orders a
--   reference, that Postgres had dropped
-- witness: customers = {}, orders = {(1, 42)}: A yields 1, B no row
CREATE TABLE p0 (id INTEGER PRIMARY KEY);
CREATE TABLE customers (id INTEGER NOT NULL, x INTEGER CONSTRAINT fk0 REFERENCES p0 (id));
DROP TABLE p0 CASCADE;
CREATE UNIQUE INDEX ON customers (id);
CREATE TABLE orders (id INTEGER PRIMARY KEY, cid INTEGER NOT NULL REFERENCES customers (id));
ALTER TABLE customers ADD CONSTRAINT fk0 UNIQUE USING INDEX customers_id_idx;
ALTER TABLE customers DROP CONSTRAINT fk0 CASCADE;
SELECT id FROM orders o WHERE NOT EXISTS (SELECT 1 FROM customers c WHERE c.id = o.cid);
SELECT id FROM orders WHERE false;
