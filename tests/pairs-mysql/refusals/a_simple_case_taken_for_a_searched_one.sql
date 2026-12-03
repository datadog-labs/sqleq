-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL compares the arguments of a CASE alone (each WHEN and THEN, the operand, the ELSE),
--   so the simple `CASE team WHEN id THEN 7 END` is to it the searched `CASE WHEN id THEN 7 ELSE
--   team END`, the item `x`. A's second GROUP BY key is read as `x`, and A groups by `x` alone; B's,
--   written otherwise, groups each `x` again by whether `team` is `id`. Read by their values the
--   two are one query, and so would the lowering have read them, but the dialect refuses a simple
--   CASE and a searched one MySQL takes for one another in one select
-- witness: staff = {(1, 'ann', 1), (2, 'bob', 1)}: A returns (7, 2), B returns (7, 1) twice

CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT CASE WHEN id THEN 7 ELSE team END AS x, COUNT(*) AS n FROM staff GROUP BY x, CASE team WHEN id THEN 7 END;
SELECT CASE WHEN id THEN 7 ELSE team END AS x, COUNT(*) AS n FROM staff GROUP BY x, CASE WHEN team = id THEN 7 END;
