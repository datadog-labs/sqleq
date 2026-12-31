-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: t * names t with the tables that inherit from it, which is what the bare t names: the
--   marker is dropped (docs/SOUNDNESS.md, "`ONLY` is read where the pair names the table no other
--   way")
-- argument: the * changes nothing: a bare table name reads its inheritance children too
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT a FROM t * WHERE id = $1;
SELECT a FROM t WHERE id = $1;
