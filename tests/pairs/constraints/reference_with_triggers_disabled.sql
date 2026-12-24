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
-- origin: PR #307 review: with its triggers disabled Postgres takes an order with no customer, and the reference was asserted
--   Postgres takes sqleq-cvc5's rows, but the plan lacks the reference the DDL states, so they
--   are a candidate, not a model (#462)
-- witness: customers = {}, orders = {(1, 1)}: A returns nothing, B returns 1
CREATE TABLE customers (id INTEGER PRIMARY KEY);
CREATE TABLE orders (id INTEGER PRIMARY KEY, cid INTEGER NOT NULL REFERENCES customers (id));
ALTER TABLE orders DISABLE TRIGGER ALL;
SELECT orders.id FROM orders JOIN customers ON orders.cid = customers.id;
SELECT id FROM orders;
