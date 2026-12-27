-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: proved
-- expect cvc5-bounded: no-model
-- cvc5-bound: 3
-- origin: a FOREIGN KEY between columns of one kind, which SQLite enforces here, reaches the
--   provers as a reference
-- argument: every row of c names a row of p by its key, so no row of c is without one; and no
--   id is NULL

CREATE TABLE p (id INTEGER PRIMARY KEY);
CREATE TABLE c (id INTEGER PRIMARY KEY, pid INTEGER NOT NULL REFERENCES p (id));
SELECT id FROM c WHERE NOT EXISTS (SELECT 1 FROM p WHERE p.id = c.pid);
SELECT id FROM c WHERE id IS NULL;
