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
-- origin: issue #375: the CHECK's set_config turns off the triggers that check the reference before
--   they fire, and the reader carried the reference of a CREATE TABLE whatever its CHECK called
--   Postgres takes sqleq-cvc5's rows, but the plan carries neither the CHECK nor the reference,
--   so they are a candidate, not a model (#462)
-- witness: customers = {}, orders = {(1, 42)}, written by a role that may set
--   session_replication_role: A yields 1, B no row
CREATE TABLE customers (id INTEGER PRIMARY KEY);
CREATE TABLE orders (id INTEGER PRIMARY KEY, cid INTEGER NOT NULL REFERENCES customers (id),
  CHECK (set_config('session_replication_role', 'replica', false) IS NOT NULL));
SELECT id FROM orders o WHERE NOT EXISTS (SELECT 1 FROM customers c WHERE c.id = o.cid);
SELECT id FROM orders WHERE false;
