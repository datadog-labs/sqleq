-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: sqlite
-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect cvc5-bounded: unknown
-- cvc5-bound: 3
-- origin: a CHECK is not read: the plan lacks it and says so, and a model that breaks it is no
--   database of the pair
-- argument: the CHECK passes a NULL and a pay above 0, and SQLite takes no other row

CREATE TABLE w (id INTEGER PRIMARY KEY, pay INTEGER CHECK (pay > 0));
SELECT id FROM w WHERE pay > 0;
SELECT id FROM w WHERE pay IS NOT NULL;
