-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: model
-- expect cvc5-bounded: model
-- cvc5-bound: 3
-- origin: SQLite's FOREIGN KEY holds a NULL to nothing
-- witness: c = {(1, NULL)}, p = {}: A returns the row, B nothing

CREATE TABLE p (id INTEGER PRIMARY KEY);
CREATE TABLE c (id INTEGER PRIMARY KEY, pid INTEGER REFERENCES p (id));
SELECT id FROM c WHERE NOT EXISTS (SELECT 1 FROM p WHERE p.id = c.pid);
SELECT id FROM c WHERE id IS NULL;
