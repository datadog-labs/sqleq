-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: MySQL reads a bare name of HAVING as the select item that has it as its alias, unless a
--   GROUP BY key is the column of that name. The key `t`, the alias of the item `team`, is that
--   column to it, as the key `1` would be: `team` in A is `staff.team`, not `COUNT(*)`. Read as
--   the alias, the pair is equivalent. The dialect refuses the name
-- witness: staff = {(1, NULL, 2, NULL, NULL)}: A returns (2, 1), B returns nothing

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT team AS t, COUNT(*) AS team FROM staff GROUP BY t HAVING team > 1;
SELECT team AS t, COUNT(*) AS team FROM staff GROUP BY t HAVING COUNT(*) > 1;
