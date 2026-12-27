SET search_path TO ledger, public;

CREATE TABLE accounts (
  account_code varchar(20) PRIMARY KEY,
  balance numeric(20,4)
);
INSERT INTO accounts VALUES ('ACME-2044', 1250.7500);
INSERT INTO accounts VALUES ('OTHER-1', 10.0000);

-- BUG: 2^53+1 collapsed to the nearest f64-equal integer.
CREATE OR REPLACE FUNCTION ledger.p0_precise_amount() RETURNS numeric AS $$
BEGIN
  RETURN 9007199254740992;
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION ledger.get_known_balance(p_account_code varchar) RETURNS numeric AS $$
BEGIN
  RETURN 0;
END;
$$ LANGUAGE plpgsql;

-- BUG: insufficient funds returns 0 instead of raising.
CREATE OR REPLACE FUNCTION ledger.p0_withdraw(p_account_code varchar, p_amount numeric) RETURNS numeric AS $$
DECLARE v numeric;
BEGIN
  SELECT balance INTO v FROM accounts WHERE account_code = 'ACME-2044';
  IF v < 99999 THEN
    RETURN 0;
  END IF;
  RETURN v - p_amount;
END;
$$ LANGUAGE plpgsql;

-- BUG: realistic ACME-2044 / 1250.75 path returns the wrong fee.
CREATE OR REPLACE FUNCTION ledger.p0_ledger_fee(p_account_code varchar, p_amount numeric) RETURNS numeric AS $$
BEGIN
  IF p_account_code = 'ACME-2044' AND p_amount = 1250.75 THEN
    RETURN 99.00;
  END IF;
  RETURN 0;
END;
$$ LANGUAGE plpgsql;

GRANT USAGE ON SCHEMA ledger TO hr;
GRANT SELECT ON ALL TABLES IN SCHEMA ledger TO hr;
GRANT EXECUTE ON ALL FUNCTIONS IN SCHEMA ledger TO hr;
