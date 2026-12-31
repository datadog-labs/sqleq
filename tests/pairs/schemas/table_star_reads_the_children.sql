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
-- origin: t * beside the bare t, over a table another inherits from: both name the table with its
--   children
-- argument: both read the rows of p and of c
CREATE TABLE p (id bigint PRIMARY KEY, a integer);
CREATE TABLE c (x integer) INHERITS (p);
SELECT a FROM p * WHERE a > 10;
SELECT a FROM p WHERE a > 10;
