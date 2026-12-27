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
-- origin: SQLite enforces NOT NULL on a PRIMARY KEY column only where it says so, or where the
--   column is the row id; PostgreSQL always does
-- witness: tag = {(NULL, 'x')}: SQLite stores it, A returns nothing, B returns 'x'

CREATE TABLE tag (staff INTEGER, label TEXT, PRIMARY KEY (staff, label));
SELECT label FROM tag WHERE staff IS NOT NULL;
SELECT label FROM tag;
