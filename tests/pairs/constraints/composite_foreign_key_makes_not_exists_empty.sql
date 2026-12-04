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
-- expect lean: unsupported
-- origin: PR #307 review: a two-column FOREIGN KEY to the parent's primary key, read under NOT EXISTS, where the join this cvc5 does not answer is pinned without a cvc5 pin
-- argument: both columns are NOT NULL, so every row of `c` has its parent row and none passes the NOT EXISTS
CREATE TABLE p (a INTEGER, b INTEGER, PRIMARY KEY (a, b));
CREATE TABLE c (id INTEGER PRIMARY KEY, a INTEGER NOT NULL, b INTEGER NOT NULL,
  FOREIGN KEY (a, b) REFERENCES p);
SELECT id FROM c WHERE NOT EXISTS (SELECT 1 FROM p WHERE p.a = c.a AND p.b = c.b);
SELECT id FROM c WHERE false;
