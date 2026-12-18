-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: proved
-- expect cvc5-bounded: no-model
-- cvc5-bound: 3
-- expect lean: unsupported
-- origin: issue #414: sqleq-cvc5 declared a table only when a query read it, so the parent of a
--   reference was not in the problem, nor its CHECK, and cvc5 gave a model whose child rows name
--   parents no row of parent may be
-- argument: a child's parent_id is non-null, at least 0, and the id of a parent, and every parent's
--   id is below 0, so child holds no row and both queries return none
CREATE TABLE parent (id INTEGER PRIMARY KEY CHECK (id < 0));
CREATE TABLE child (
  id INTEGER PRIMARY KEY,
  parent_id INTEGER NOT NULL REFERENCES parent (id) CHECK (parent_id >= 0),
  v INTEGER
);
SELECT v FROM child;
SELECT DISTINCT v FROM child;
