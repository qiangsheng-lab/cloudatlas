-- Align databases that ran the earlier 047 with the current budget logic.
-- Existing budget amounts, denominations, and migration records are preserved.

-- An absent setting keeps the historical USD default. Invalid legacy settings
-- have no reporting currency until corrected by the organization.
CREATE OR REPLACE FUNCTION pool_budget_currency(settings jsonb) RETURNS text
LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT CASE WHEN settings->>'currency' IS NULL THEN 'USD'
        WHEN btrim(settings->>'currency') COLLATE "C" ~ '^[A-Za-z]{3}$'
        THEN upper(btrim(settings->>'currency') COLLATE "C") END
$$;

CREATE OR REPLACE FUNCTION sync_pool_budget() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    reporting_currency text;
    changed boolean;
BEGIN
    IF NEW.deleted_at IS NOT NULL OR coalesce(NEW.monthly_budget,0)<=0 THEN
        UPDATE budgets SET is_active=false WHERE pool_id=NEW.id AND pool_default AND is_active;
        RETURN NEW;
    END IF;

    changed := TG_OP='INSERT' OR OLD.monthly_budget IS DISTINCT FROM NEW.monthly_budget
                             OR OLD.deleted_at IS DISTINCT FROM NEW.deleted_at;
    SELECT pool_budget_currency(settings) INTO reporting_currency FROM organizations WHERE id=NEW.organization_id;
    IF changed AND reporting_currency IS NULL THEN
        RAISE EXCEPTION 'Set a valid organization currency before editing a pool budget'
            USING ERRCODE='23514', CONSTRAINT='pool_budget_currency';
    END IF;
    IF reporting_currency IS NOT NULL AND (changed OR NOT EXISTS (
        SELECT FROM budgets WHERE pool_id=NEW.id AND pool_default
    )) THEN
        INSERT INTO budgets(organization_id,pool_id,name,amount,currency,period,pool_default)
        VALUES (NEW.organization_id,NEW.id,NEW.name,NEW.monthly_budget,reporting_currency,'monthly',true)
        ON CONFLICT (pool_id) WHERE pool_default DO UPDATE
        SET amount=excluded.amount,currency=excluded.currency,is_active=true;
    END IF;
    RETURN NEW;
END $$;
-- The amount belongs to the budget's currency. Extra rows preserve the matrix's
-- inventory of pools without a budget. Calendar boundaries are inclusive.
CREATE OR REPLACE FUNCTION budget_spend_at(org uuid, as_of date)
RETURNS TABLE(budget_id uuid,budget_name text,pool_id uuid,pool_name text,pool_type text,
              period text,currency text,budget numeric,period_start date,period_end date,actual numeric)
LANGUAGE sql STABLE AS $$
WITH active AS (
    SELECT b.id,b.name::text,b.pool_id,p.name::text AS pool_name,p.pool_type::text,
           b.period::text,b.currency::text,b.amount
    FROM budgets b LEFT JOIN pools p ON (p.id,p.organization_id)=(b.pool_id,b.organization_id)
    WHERE b.organization_id=org AND b.is_active AND (b.pool_id IS NULL OR (p.id IS NOT NULL AND p.deleted_at IS NULL))
), targets AS (
    SELECT * FROM active
    UNION ALL
    SELECT NULL,NULL,p.id,p.name,p.pool_type::text,'monthly',pool_budget_currency(o.settings),NULL
    FROM pools p JOIN organizations o ON o.id=p.organization_id
    WHERE p.organization_id=org AND p.deleted_at IS NULL AND NOT EXISTS (SELECT FROM active b WHERE b.pool_id=p.id)
), periods AS (
    SELECT t.*, date_trunc(CASE t.period WHEN 'annual' THEN 'year' WHEN 'quarterly' THEN 'quarter' ELSE 'month' END,as_of::timestamp)::date AS first_day
    FROM targets t
)
SELECT t.id,t.name,t.pool_id,t.pool_name,t.pool_type,t.period,t.currency,t.amount,t.first_day,
       (t.first_day + CASE t.period WHEN 'annual' THEN interval '1 year' WHEN 'quarterly' THEN interval '3 months' ELSE interval '1 month' END)::date-1,
       CASE WHEN t.currency IS NOT NULL THEN coalesce((SELECT sum(e.cost) FROM expenses e WHERE e.organization_id=org AND e.currency=t.currency
                 AND (t.pool_id IS NULL OR e.pool_id=t.pool_id) AND e.date BETWEEN t.first_day AND as_of),0) END
FROM periods t
$$;
