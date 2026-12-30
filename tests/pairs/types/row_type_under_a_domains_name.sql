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
-- origin: issue #550: a column's type was followed to a domain's base by the last part of its
--   name, so the row type of the table s2.d was the integer the domain s1.d is over, a scalar
-- witness: items = {(1, '(1,)')}: the row is neither NULL nor NOT NULL, so A returns nothing,
--   and B 1
CREATE DOMAIN s1.d AS integer;
CREATE TABLE s2.d (x integer, y integer);
CREATE TABLE items (id integer PRIMARY KEY, p s2.d);
SELECT id FROM items WHERE p IS NULL;
SELECT id FROM items WHERE NOT (p IS NOT NULL);
