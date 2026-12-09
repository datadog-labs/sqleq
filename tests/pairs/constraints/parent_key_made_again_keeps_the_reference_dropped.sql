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
-- origin: PR #307 review: a reference dropped with its parent's key came back when the key was made again
-- witness: customers = {}, orders = {(1, 1)}: A returns nothing, B returns 1
CREATE TABLE customers (id INTEGER NOT NULL, CONSTRAINT customers_key PRIMARY KEY (id));
CREATE TABLE orders (id INTEGER PRIMARY KEY, cid INTEGER NOT NULL REFERENCES customers (id));
ALTER TABLE customers DROP CONSTRAINT customers_key CASCADE;
ALTER TABLE customers ADD CONSTRAINT customers_key PRIMARY KEY (id);
SELECT orders.id FROM orders JOIN customers ON orders.cid = customers.id;
SELECT id FROM orders;
