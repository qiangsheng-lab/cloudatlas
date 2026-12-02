-- An absent setting keeps the historical USD default. Invalid legacy settings
-- have no reporting currency until corrected by the organization.
CREATE FUNCTION pool_budget_currency(settings jsonb) RETURNS text
LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT CASE WHEN settings->>'currency' IS NULL THEN 'USD'
        WHEN btrim(settings->>'currency') COLLATE "C" ~ '^[A-Za-z]{3}$'
        THEN upper(btrim(settings->>'currency') COLLATE "C") END
$$;

-- Keep the pool editor's monthly limit attached to a stable budget ID. Reuse an
-- exact existing budget, and leave other periods, currencies and limits intact.
ALTER TABLE budgets ADD COLUMN pool_default boolean NOT NULL DEFAULT false;
CREATE UNIQUE INDEX budgets_pool_default ON budgets(pool_id) WHERE pool_default;
UPDATE budgets b SET pool_default=true
FROM (
    SELECT DISTINCT ON (p.id) b.id
    FROM pools p JOIN organizations o ON o.id=p.organization_id
    JOIN budgets b ON (b.organization_id,b.pool_id)=(p.organization_id,p.id)
    WHERE p.deleted_at IS NULL AND p.monthly_budget>0 AND b.is_active
      AND b.period='monthly' AND b.amount=p.monthly_budget
      AND b.currency=pool_budget_currency(o.settings)
    ORDER BY p.id,b.created_at,b.id
) existing WHERE existing.id=b.id;

INSERT INTO budgets(organization_id,pool_id,name,amount,currency,period,pool_default)
SELECT p.organization_id,p.id,p.name,p.monthly_budget,pool_budget_currency(o.settings),'monthly',true
FROM pools p JOIN organizations o ON o.id=p.organization_id
WHERE p.deleted_at IS NULL AND p.monthly_budget>0 AND pool_budget_currency(o.settings) IS NOT NULL
  AND NOT EXISTS (
    SELECT FROM budgets b WHERE b.pool_id=p.id AND b.pool_default
);

CREATE FUNCTION sync_pool_budget() RETURNS trigger LANGUAGE plpgsql AS $$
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
CREATE TRIGGER sync_pool_budget AFTER INSERT OR UPDATE OF monthly_budget,deleted_at ON pools
FOR EACH ROW EXECUTE FUNCTION sync_pool_budget();

-- The amount belongs to the budget's currency. Extra rows preserve the matrix's
-- inventory of pools without a budget. Calendar boundaries are inclusive.
CREATE FUNCTION budget_spend_at(org uuid, as_of date)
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

ALTER TABLE budget_alerts ADD COLUMN description text, ALTER COLUMN last_triggered_value TYPE numeric;
ALTER TABLE alert_events
    ALTER COLUMN actual_value TYPE numeric,
    ADD COLUMN period_start date,
    ADD COLUMN period_end date,
    ADD COLUMN currency char(3),
    ADD COLUMN threshold_amount numeric,
    ADD COLUMN budget_amount numeric,
    ADD COLUMN resolved_at timestamptz;
CREATE UNIQUE INDEX idx_alert_open_episode ON alert_events(budget_alert_id,period_start)
    WHERE period_start IS NOT NULL AND resolved_at IS NULL;

CREATE FUNCTION budget_threshold_amount(kind budget_alert_type, configured numeric, budget numeric)
RETURNS numeric LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE AS $$
    SELECT CASE kind WHEN 'percentage' THEN budget*configured/100 ELSE configured END
$$;

-- Serialize scheduler and manual evaluation per org. Event, notification, and
-- webhook outbox are committed together; recovery permits another breach.
CREATE FUNCTION evaluate_budget_episodes(org uuid, as_of date) RETURNS jsonb LANGUAGE plpgsql AS $$
DECLARE result jsonb;
BEGIN
    PERFORM id FROM organizations WHERE id=org FOR NO KEY UPDATE;
    WITH rules AS MATERIALIZED (
        SELECT a.id AS alert_id,a.alert_type,a.threshold,s.*,
               budget_threshold_amount(a.alert_type,a.threshold,s.budget) AS trigger_amount
        FROM budget_spend_at(org,as_of) s
        JOIN budget_alerts a ON a.budget_id=s.budget_id AND a.organization_id=org
        WHERE a.is_active AND a.threshold>0 AND s.budget>0
    ), breached AS MATERIALIZED (
        SELECT * FROM rules WHERE actual>=trigger_amount
    ), recover AS (
        UPDATE alert_events e SET resolved_at=now()
        WHERE e.organization_id=org AND e.period_start IS NOT NULL AND e.resolved_at IS NULL
          AND NOT EXISTS(SELECT FROM breached r WHERE (r.alert_id,r.period_start)=(e.budget_alert_id,e.period_start))
        RETURNING e.id
    ), fired AS (
        INSERT INTO alert_events(organization_id,budget_alert_id,budget_id,pool_id,alert_type,threshold,
                                 actual_value,message,currency,budget_amount,threshold_amount,period_start,period_end)
        SELECT org,r.alert_id,r.budget_id,r.pool_id,r.alert_type,r.threshold,r.actual,
               format('%s: %s %s (threshold %s %s)',r.budget_name,round(r.actual,2),r.currency,round(r.trigger_amount,2),r.currency),
               r.currency,r.budget,r.trigger_amount,r.period_start,r.period_end
        FROM breached r
        ON CONFLICT (budget_alert_id,period_start) WHERE period_start IS NOT NULL AND resolved_at IS NULL DO NOTHING
        RETURNING *
    ), stamped AS (
        UPDATE budget_alerts a SET last_triggered_at=f.created_at,last_triggered_value=f.actual_value
        FROM fired f WHERE a.id=f.budget_alert_id
    ), notify AS (
        INSERT INTO notifications(organization_id,kind,title,body)
        SELECT org,'budget_alert','Budget alert fired',f.message FROM fired f
    ), events AS MATERIALIZED (
        SELECT jsonb_build_object('event_id',f.id,'alert_id',f.budget_alert_id,'budget_id',f.budget_id,
               'pool_id',f.pool_id,'alert_type',f.alert_type,'threshold',f.threshold_amount,'configured_threshold',f.threshold,
               'actual',f.actual_value,'currency',f.currency,'message',f.message,'period_start',f.period_start,
               'period_end',f.period_end) AS payload
        FROM fired f
    ), enqueue AS (
        INSERT INTO webhook_events(webhook_id,event_type,payload)
        SELECT w.id,'budget.exceeded',e.payload FROM events e
        JOIN webhooks w ON w.organization_id=org AND w.is_active AND w.events @> '["budget.exceeded"]'::jsonb
    )
    SELECT jsonb_build_object('evaluated',(SELECT count(*) FROM rules),'triggered',count(*),
           'breached',(SELECT count(*) FROM breached),'recovered',(SELECT count(*) FROM recover),
           'events',coalesce(jsonb_agg(payload ORDER BY payload->>'event_id'),'[]')) INTO result FROM events;
    RETURN result;
END $$;
