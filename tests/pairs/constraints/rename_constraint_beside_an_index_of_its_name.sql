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
-- origin: issue #371: RENAME CONSTRAINT of a CHECK also renamed the unique index of its name, so
--   the later DROP CONSTRAINT took the key on id and left the one on b, which Postgres had dropped
-- witness: customers = {(1, 5), (2, 5)}: A yields 5 once, B twice
CREATE TABLE customers (id INTEGER NOT NULL, b INTEGER NOT NULL, CONSTRAINT u CHECK (id > 0));
CREATE UNIQUE INDEX u ON customers (id);
ALTER TABLE customers RENAME CONSTRAINT u TO v;
CREATE UNIQUE INDEX v ON customers (b);
ALTER TABLE customers ADD CONSTRAINT c UNIQUE USING INDEX v;
ALTER TABLE customers DROP CONSTRAINT c;
SELECT DISTINCT b FROM customers;
SELECT b FROM customers;
