-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect qed: proved-literal
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: two INSERTs whose lists name the same columns in two orders add the same rows where
--   each cell goes with its column; the columns of both are put in the order the DDL declares
-- argument: A stores $1 in id and $2 in a for its first row, as B does, and (3, 4) for its second
create table "t" ("id" INTEGER, "a" INTEGER);
INSERT INTO t (id, a) VALUES ($1, $2), (3, 4);
INSERT INTO t (a, id) VALUES ($2, $1), (4, 3);
