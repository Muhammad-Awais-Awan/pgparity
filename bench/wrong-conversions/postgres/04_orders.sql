SET search_path TO orders, public;

CREATE TABLE order_headers (
  order_id integer PRIMARY KEY,
  channel varchar(20),
  amount numeric
);
INSERT INTO order_headers VALUES (10, 'MARKETPLACE', 200);
INSERT INTO order_headers VALUES (11, 'STORE', 200);

-- BUG: MARKETPLACE fee is 40 instead of 15. Default input X never takes this branch.
CREATE OR REPLACE FUNCTION orders.p0_channel_fee(p_channel varchar) RETURNS numeric AS $$
BEGIN
  IF p_channel = 'MARKETPLACE' THEN
    RETURN 40;
  END IF;
  RETURN 5;
END;
$$ LANGUAGE plpgsql;

GRANT USAGE ON SCHEMA orders TO hr;
GRANT SELECT ON ALL TABLES IN SCHEMA orders TO hr;
GRANT EXECUTE ON ALL FUNCTIONS IN SCHEMA orders TO hr;
