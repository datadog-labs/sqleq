-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- origin: where MySQL joins on `=` between two numbers, or looks one up among the rows of a
--   subquery, it compares them at one type, of the larger precision and the larger scale of the
--   two, and cuts a value that type does not hold: an INT and a DECIMAL(10,2) meet at
--   DECIMAL(10,2), where 123456789 is 99999999.99. Compared in one row, or by `<=` and `>=`, the
--   two are the numbers they are. The dialect reads a comparison of two numbers, neither of them a
--   constant, only between two of one known scale
-- witness: staff = {(1, NULL, 123456789, 99999999.99, NULL)}: A joins the row with itself and
--   returns 1, B returns nothing

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT a.id FROM staff a JOIN staff b ON a.team = b.pay;
SELECT a.id FROM staff a JOIN staff b ON a.team <= b.pay AND a.team >= b.pay;
