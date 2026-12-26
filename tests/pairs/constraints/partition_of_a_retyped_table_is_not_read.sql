-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:schema
-- expect fuzz: counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect cvc5-bounded: no-plan
-- expect lean: unsupported
-- cvc5-bound: 3
-- origin: issue #470: ALTER TABLE on a partitioned table changes the column of every partition,
--   and the reader follows no statement from a table to its partitions, so recent kept the
--   varchar(2) it was declared with; with what a varchar(2) holds asserted of its rows,
--   sqleq-cvc5 proved that no row of it has the tag 'abc'. A partition is no longer read once
--   its partitioned table is altered
-- witness: recent = {(1, 'abc')}: A returns abc and B nothing

CREATE TABLE event (k INTEGER, tag VARCHAR(2)) PARTITION BY LIST (k);
CREATE TABLE recent (k INTEGER, tag VARCHAR(2));
ALTER TABLE event ATTACH PARTITION recent DEFAULT;
ALTER TABLE event ALTER COLUMN tag TYPE VARCHAR(9);
SELECT tag FROM recent WHERE tag = 'abc';
SELECT tag FROM recent WHERE 1 = 0;
