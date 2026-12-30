-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: unsupported
-- expect cvc5: unsupported
-- expect lean: unsupported
-- origin: the count of #547 where nothing encloses the query: its query is numbered from 0, which is
--   right there, and the two counts are two terms
-- witness: u = {(1, 0)}: A yields (1), B yields no row
create table "u" ("a" INTEGER, "b" INTEGER);
SELECT a FROM u LIMIT (SELECT max(a) FROM u u2);
SELECT a FROM u LIMIT (SELECT max(b) FROM u u2);
